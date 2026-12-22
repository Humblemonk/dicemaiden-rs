//! Roll executor: `DiceRoll` → `RollResult`.
//!
//! The public entry point is [`roll_dice`].  It inspects the [`Modifier`] list
//! on the incoming [`DiceRoll`] and dispatches to a specialised handler for any
//! game system that needs non-standard resolution.  All other rolls go through
//! the standard pipeline described below.
//!
//! # Standard pipeline
//!
//! ```text
//! 1. Roll N (+ advantage/disadvantage extras) dice (sides S)
//! 2. drop the advantage/disadvantage surplus  — adv#, dis#
//! 3. apply_dice_modifying_modifiers   — explode, implode, reroll
//! 4. apply_keep_drop_modifiers        — keep high/low/middle, drop lowest
//! 5. sum kept dice → result.total
//! 6. apply_mathematical_modifiers     — +N, -N, *N, /N, +Nd6, …
//! 7. apply_special_system_modifiers   — success counting, botch, Godbound, …
//! 8. sort rolls (unless `ul` flag set)
//! ```
//!
//! **`adv#`/`dis#` drop before exploding**, intentionally: dice they drop are
//! never reconsidered for explosion.  Do not change this ordering.
//!
//! Step 2 and step 4 are deliberately distinct.  `d#`/`k#` (step 4) run after
//! explosions and can therefore drop exploded dice; `adv#`/`dis#` (step 2) run
//! against the initial pool only, which is what Open Legend requires.
//!
//! Imploded dice (`i#`) never enter the pool at all: they are held in
//! `implosion_rolls` and subtracted at step 5, so no keep/drop or success
//! count can ever see them.
//!
//! # Specialised handlers
//!
//! Checked in this order, before the standard pipeline; the first match takes
//! the whole roll.  Other game systems run inside the standard pipeline, at
//! step 7.
//!
//! | Handler function                  | System                        |
//! |-----------------------------------|-------------------------------|
//! | `handle_broken_empires_roll`      | The Broken Empires skill test |
//! | `handle_conan_skill_roll`         | Conan 2d20 skill checks       |
//! | `handle_conan_combat_roll`        | Conan combat / hit location   |
//! | `handle_wfrp_roll`                | Warhammer Fantasy Roleplay 4e |
//! | `handle_d6_system_roll`           | D6 System (wild die)          |
//! | `handle_marvel_multiverse_roll`   | Marvel Multiverse RPG         |
//! | `handle_savage_worlds_roll`       | Savage Worlds (trait + wild)  |
//! | `handle_brave_new_world_roll`     | Brave New World               |
//! | `handle_silhouette_roll`          | Silhouette (count highest)    |
//! | `handle_mutants_masterminds_roll` | Mutants & Masterminds DC 10   |
//! | `handle_mothership_roll`          | Mothership RPG (1d100 ≤ stat) |
//!
//! `handle_vtm5_roll` (Vampire: the Masquerade 5e) is called from step 7.
//!
//! `roll_dice` obtains one RNG via `rng::get_dice_rng` (ChaCha20 / StdRng
//! seeded with OS entropy + timestamp + thread/process/ASLR entropy) and
//! threads it through nested dice operands, so one expression draws from one
//! generator.  `roll_dice_with_rng` accepts the generator instead, which is
//! what lets the test suite seed a roll and pin its exact result.

use super::budget;
use super::parser::{ModifierKind, modifier_kind};
use super::rng::get_dice_rng;
use super::{
    ALIEN_MAX_STRESS, DiceGroup, DiceRoll, ESSENCE20_RANKS, HeroSystemType, LaserFeelingsType,
    MAX_DICE, MOTHERSHIP_MAX_TARGET, Modifier, RollResult, noun,
};
use anyhow::{Result, anyhow};
use rand::{Rng, RngExt};

/// The parser enforces MAX_DICE on the written dice count before advantage
/// extras are known; this applies it to the whole pool.
const MAX_DICE_POOL: u64 = MAX_DICE as u64;

/// Net advantage level: advantage and disadvantage cancel each other out, per
/// the Open Legend SRD ("find the difference between the two values").
/// Positive is advantage, negative is disadvantage.
fn net_advantage_level(modifiers: &[Modifier]) -> i64 {
    modifiers
        .iter()
        .fold(0i64, |level, modifier| match modifier {
            Modifier::Advantage(count) => level + i64::from(*count),
            Modifier::Disadvantage(count) => level - i64::from(*count),
            _ => level,
        })
}

pub fn roll_dice(dice: DiceRoll) -> Result<RollResult> {
    roll_dice_with_rng(dice, &mut get_dice_rng())
}

/// Roll `dice` drawing from `rng`.
///
/// Nested dice operands (`+2d6`) recurse through here with the *same* `rng`, so
/// a caller that supplies a seeded generator gets a fully reproducible roll —
/// which is what lets the test suite pin systems whose dice are fixed by the
/// system rather than by notation. It also means one expression builds one
/// generator, not one per operand.
pub fn roll_dice_with_rng(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    // Validation check
    if dice.sides < 1 {
        return Err(anyhow!("A die needs at least 1 side, like `1d6`"));
    }
    if dice.count == 0 {
        return Err(anyhow!("Roll at least 1 die, like `1d6`"));
    }
    validate_operand_modifiers(&dice)?;

    // Charged before dispatch so system handlers and dice operands (which
    // recurse through here) count against the request too.
    let _request = budget::RequestScope::enter();
    budget::charge(u64::from(dice.count))?;

    let has_broken_empires = dice
        .modifiers
        .iter()
        .any(|modifier| matches!(modifier, Modifier::BrokenEmpires(..)));
    let spends_favor = dice
        .modifiers
        .iter()
        .any(|modifier| matches!(modifier, Modifier::BrokenEmpiresFavor(_)));

    if spends_favor && !has_broken_empires {
        return Err(anyhow!(
            "Favor goes on a Broken Empires test, like `tbe55 favor2`"
        ));
    }

    // TBE validates its complete modifier list. Dispatch it before every other
    // system so a competing handler cannot silently claim the roll and ignore
    // the TBE modifier.
    if has_broken_empires {
        return handle_broken_empires_roll(dice, rng);
    }

    // Check for Conan system handlers
    let has_conan_skill = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::ConanSkill(_)));

    if has_conan_skill {
        return handle_conan_skill_roll(dice, rng);
    }

    let has_conan_combat = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::ConanCombat(_)));

    if has_conan_combat {
        return handle_conan_combat_roll(dice, rng);
    }

    let has_wfrp = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::Wfrp(_)));

    if has_wfrp {
        return handle_wfrp_roll(dice, rng);
    }

    // Check if this is a D6 System roll - handle it specially
    let has_d6_system = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::D6System(_)));

    if has_d6_system {
        return handle_d6_system_roll(dice, rng);
    }

    let has_marvel_multiverse = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::MarvelMultiverse(_, _)));

    if has_marvel_multiverse {
        return handle_marvel_multiverse_roll(dice, rng);
    }

    // Check if this is a Savage Worlds roll - handle it specially
    let has_savage_worlds = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::SavageWorlds(_)));

    if has_savage_worlds {
        // For Savage Worlds, handle it completely differently
        return handle_savage_worlds_roll(dice, rng);
    }

    let has_brave_new_world = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::BraveNewWorld(_)));

    if has_brave_new_world {
        return handle_brave_new_world_roll(dice, rng);
    }

    // Check if this is a Silhouette roll - handle it specially
    let has_silhouette = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::Silhouette(_)));

    if has_silhouette {
        return handle_silhouette_roll(dice, rng);
    }

    // Check if this is a Mutants & Masterminds roll - handle it specially
    let has_mutants_masterminds = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::MutantsMasterminds));

    if has_mutants_masterminds {
        return handle_mutants_masterminds_roll(dice, rng);
    }

    // Check if this is a Mothership roll - handle it specially
    let has_mothership = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::Mothership(_, _)));

    if has_mothership {
        return handle_mothership_roll(dice, rng);
    }

    let mut result = RollResult::from_dice(&dice);

    // Advantage/disadvantage rolls extra dice into the initial pool; the surplus
    // is discarded below, before any explosion runs.
    let advantage_level = net_advantage_level(&dice.modifiers);
    let extra_dice = advantage_level.unsigned_abs();
    let pool_size = u64::from(dice.count) + extra_dice;

    if pool_size > MAX_DICE_POOL {
        return Err(anyhow!(
            "Roll at most {MAX_DICE_POOL} dice at once (advantage and disadvantage add {extra_dice} {})",
            noun(extra_dice, "die", "dice")
        ));
    }
    budget::charge(extra_dice)?;

    // Normal dice rolling flow for non-special systems
    // Initial dice rolls
    for _ in 0..pool_size {
        let roll = rng.random_range(1..=dice.sides as i32);
        result.individual_rolls.push(roll);
    }

    // Create initial dice group for the base dice
    let rolls = result.individual_rolls.clone();
    push_dice_group(
        &mut result,
        format!("{}d{}", pool_size, dice.sides),
        rolls,
        "base",
    );

    // Discard the advantage/disadvantage surplus *before* exploding, so dice
    // gained from explosions are never reconsidered for the drop.
    if extra_dice > 0 {
        let surplus = extra_dice as usize;
        if advantage_level > 0 {
            drop_dice(&mut result, surplus)?;
        } else {
            drop_highest_dice(&mut result, surplus);
        }
        update_base_group(&mut result);
    }

    // Apply modifiers in the correct order for mathematical precedence
    // 1. Apply dice-modifying modifiers first (exploding, rerolls, etc.)
    apply_dice_modifying_modifiers(&mut result, rng, &dice)?;

    // 2. Apply keep/drop modifiers
    apply_keep_drop_modifiers(&mut result, &dice)?;

    // 3. Calculate base total from remaining dice
    if result.kept_rolls.is_empty() {
        result.kept_rolls = result.individual_rolls.clone();
    }
    result.total = checked_sum(&result.kept_rolls)?;

    // 3b. Subtract imploded dice from the dice total, before any math modifiers
    result.total = result
        .total
        .checked_sub(checked_sum(&result.implosion_rolls)?)
        .ok_or_else(result_too_large)?;

    // 4. Apply mathematical modifiers (add, subtract, multiply, divide)
    apply_mathematical_modifiers(&mut result, &dice, rng)?;

    // 5. Apply special system modifiers (after math modifiers for proper precedence)
    apply_special_system_modifiers(&mut result, &dice, rng)?;

    // 6. Sort rolls unless unsorted flag is set
    if !dice.unsorted {
        sort_result_rolls(&mut result);
    }

    Ok(result)
}

// Separate function for dice-modifying modifiers
fn apply_dice_modifying_modifiers(
    result: &mut RollResult,
    rng: &mut impl Rng,
    dice: &DiceRoll,
) -> Result<()> {
    // Dice present before any modifier ran. Explosions append to
    // `individual_rolls`; implode must only ever consider the dice that were
    // actually rolled from the expression, so that `e10 i1` and `i1 e10` agree.
    let original_dice_count = result.individual_rolls.len();

    for modifier in &dice.modifiers {
        if let Some(rule) = RerollRule::from_modifier(modifier) {
            reroll_dice(result, rng, rule, dice.sides)?;
            update_base_group(result);
            continue;
        }
        match modifier {
            Modifier::Explode(threshold) => {
                explode_dice(result, rng, *threshold, dice.sides, false, dice)?;
                update_base_group(result);
            }
            Modifier::ExplodeIndefinite(threshold) => {
                explode_dice(result, rng, *threshold, dice.sides, true, dice)?;
                update_base_group(result);
            }
            Modifier::Implode(threshold) => {
                implode_dice(result, rng, *threshold, dice.sides, original_dice_count)?;
            }
            _ => {} // Handle other modifiers later
        }
    }
    Ok(())
}

// Separate function for keep/drop modifiers
fn apply_keep_drop_modifiers(result: &mut RollResult, dice: &DiceRoll) -> Result<()> {
    // Apply modifiers in the order they appear, not by type. A run of drops is
    // one pass: each drop takes the lowest dice left, so together they take the
    // lowest of the pool in the same order. Glued `d1d1d1…` fit ~490 passes in
    // one request, each a full scan and copy of up to 50,000 dice.
    let mut pending_drop = 0;
    for modifier in &dice.modifiers {
        if let Modifier::Drop(count) = modifier {
            let left = result.individual_rolls.len() - pending_drop;
            pending_drop += drop_count(left, *count as usize);
            continue;
        }
        let is_keep = matches!(
            modifier,
            Modifier::KeepHigh(_) | Modifier::KeepLow(_) | Modifier::KeepMiddle(_)
        );
        if is_keep && pending_drop > 0 {
            drop_lowest_dice(result, std::mem::take(&mut pending_drop));
        }
        match modifier {
            Modifier::KeepHigh(count) => {
                if *count == 0 {
                    return Err(anyhow!("Keep at least 1 die, like `k1`"));
                }
                keep_dice(result, *count as usize, false)?;
            }
            Modifier::KeepLow(count) => {
                if *count == 0 {
                    return Err(anyhow!("Keep at least 1 die, like `k1`"));
                }
                keep_dice(result, *count as usize, true)?;
            }
            Modifier::KeepMiddle(count) => {
                if *count == 0 {
                    return Err(anyhow!("Keep at least 1 die, like `k1`"));
                }
                keep_middle_dice(result, *count as usize)?;
            }
            _ => {} // Skip modifiers already handled
        }
    }
    if pending_drop > 0 {
        drop_lowest_dice(result, pending_drop);
    }
    Ok(())
}

/// The arithmetic modifiers (`+n`, `-n`, `*n`, `/n`), lifted out of `Modifier`
/// so they can be folded into any running value (a total, a success count).
#[derive(Debug, Clone, Copy)]
enum ArithmeticOp {
    Add(i32),
    Subtract(i32),
    Multiply(i32),
    Divide(i32),
}

impl ArithmeticOp {
    /// `Ok(None)` for a modifier that is not arithmetic. Division by zero is
    /// rejected here rather than at `apply` time, so a caller that has nothing
    /// to apply the operation to still reports the same error.
    fn from_modifier(modifier: &Modifier) -> Result<Option<Self>> {
        let op = match modifier {
            Modifier::Add(value) => Self::Add(*value),
            Modifier::Subtract(value) => Self::Subtract(*value),
            Modifier::Multiply(value) => Self::Multiply(*value),
            Modifier::Divide(value) => {
                if *value == 0 {
                    return Err(anyhow!("Cannot divide by zero"));
                }
                Self::Divide(*value)
            }
            _ => return Ok(None),
        };
        Ok(Some(op))
    }

    /// Operator symbol, for rebuilding the operation as text.
    fn symbol(self) -> &'static str {
        match self {
            Self::Add(_) => "+",
            Self::Subtract(_) => "-",
            Self::Multiply(_) => "*",
            Self::Divide(_) => "/",
        }
    }

    /// The right-hand side of the operation, for rebuilding it as text.
    fn operand(self) -> i32 {
        match self {
            Self::Add(operand)
            | Self::Subtract(operand)
            | Self::Multiply(operand)
            | Self::Divide(operand) => operand,
        }
    }

    fn apply(self, value: &mut i32) -> Result<()> {
        let applied = match self {
            Self::Add(operand) => value.checked_add(operand),
            Self::Subtract(operand) => value.checked_sub(operand),
            Self::Multiply(operand) => value.checked_mul(operand),
            Self::Divide(operand) => value.checked_div(operand),
        };
        *value = applied.ok_or_else(result_too_large)?;
        Ok(())
    }
}

/// Error for arithmetic that leaves the `i32` range. Operands are not bounded
/// at parse time, so `3d6*2147483647` reaches here instead of wrapping.
pub(crate) fn result_too_large() -> anyhow::Error {
    anyhow!("The total is too big to show")
}

fn checked_sum(values: &[i32]) -> Result<i32> {
    values
        .iter()
        .try_fold(0i32, |sum, value| sum.checked_add(*value))
        .ok_or_else(result_too_large)
}

/// True for the arithmetic modifiers (`+n`, `-n`, `*n`, `/n`).
fn is_arithmetic_modifier(modifier: &Modifier) -> bool {
    matches!(
        modifier,
        Modifier::Add(_) | Modifier::Subtract(_) | Modifier::Multiply(_) | Modifier::Divide(_)
    )
}

/// Fold every arithmetic modifier into `total`, in the order the user wrote
/// them. Non-arithmetic modifiers belong to the caller's own game system and
/// are skipped here.
/// Numbers only. A handler whose roll can carry a dice operand (`+ 1d6`) must
/// use apply_modifier_expression instead, or the operand is silently dropped:
/// Savage Worlds, D6 System, Brave New World, Silhouette, Mutants &
/// Masterminds and Marvel Multiverse all did.
fn apply_arithmetic_modifiers(modifiers: &[Modifier], total: &mut i32) -> Result<()> {
    for modifier in modifiers {
        if let Some(op) = ArithmeticOp::from_modifier(modifier)? {
            op.apply(total)?;
        }
    }
    Ok(())
}

// Apply arithmetic modifiers, handling the `number / dice` form first
fn apply_mathematical_modifiers(
    result: &mut RollResult,
    dice: &DiceRoll,
    rng: &mut impl Rng,
) -> Result<()> {
    if let Some(Modifier::NumberDividedByRoll(number)) = dice.modifiers.first() {
        if result.total == 0 {
            return Err(anyhow!(
                "Can't divide by 0: the dice you divide by rolled 0"
            ));
        }
        // `i32::MIN / -1` overflows, and that panics in release too
        result.total = number
            .checked_div(result.total)
            .ok_or_else(result_too_large)?;

        let remaining_modifiers = &dice.modifiers[1..];
        if !remaining_modifiers.is_empty() {
            apply_modifier_expression(result, remaining_modifiers, POST_DIVISION_MATH_RULES, rng)?;
        }
        return Ok(());
    }

    // Standard mathematical modifier processing
    apply_modifier_expression(result, &dice.modifiers, STANDARD_MATH_RULES, rng)?;
    Ok(())
}

/// Operator for a dice-operand modifier (`+2d6`, `-1d4`, `*1d2`, `/1d3`).
#[derive(Debug, Clone, Copy)]
enum DiceOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl DiceOperator {
    /// Symbol pushed into the expression that is evaluated with precedence.
    fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Subtract => "-",
            Self::Multiply => "*",
            Self::Divide => "/",
        }
    }

    /// Label stored on the `DiceGroup`, which decides how the group renders.
    fn group_label(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Multiply => "multiply",
            Self::Divide => "divide",
        }
    }
}

/// The dice operand a math modifier carries (`+ 2d6`), if any.
fn dice_operand(modifier: &Modifier) -> Option<(&DiceRoll, DiceOperator)> {
    match modifier {
        Modifier::AddDice(dice) => Some((dice, DiceOperator::Add)),
        Modifier::SubtractDice(dice) => Some((dice, DiceOperator::Subtract)),
        Modifier::MultiplyDice(dice) => Some((dice, DiceOperator::Multiply)),
        Modifier::DivideDice(dice) => Some((dice, DiceOperator::Divide)),
        _ => None,
    }
}

/// An operand with its own target (`+ 1d6 t4f1`, the D6 Legends wild die)
/// counts its own dice, and apply_dice_operand merges that count into the
/// roll's. One with only `f#`/`b#` still joins the pool the roll's target
/// counts (`6d10 t7 + 2d10 f1` counts all 8 dice); only its failures and
/// botches are its own.
fn counts_own_dice(operand: &DiceRoll) -> bool {
    operand.modifiers.iter().any(Modifier::sets_success_count)
}

/// The `f#`/`b#` written on an operand, for the error that shows where to move it.
/// Every one is named, so the example moves all of them (`b1 f1`), not the first.
/// The counting modifiers on `operand` as written: its targets (`t8`, `tl3ds1`,
/// `tn12`), or its failure and botch counts (`f1 b`). The advice for a target
/// once always said `t7`, whatever the operand had.
fn counting_text(operand: &DiceRoll, targets: bool) -> String {
    operand
        .modifiers
        .iter()
        .filter_map(|modifier| match modifier {
            Modifier::Target(n) if targets => Some(format!("t{n}")),
            Modifier::TargetLower(n) if targets => Some(format!("tl{n}")),
            Modifier::TargetWithDoubleSuccess(t, d) if targets => Some(format!("t{t}ds{d}")),
            Modifier::TargetLowerWithDoubleSuccess(t, d) if targets => Some(format!("tl{t}ds{d}")),
            Modifier::TwoD20Test { target, .. } if targets => Some(format!("tn{target}")),
            Modifier::Failure(n) if !targets => Some(format!("f{n}")),
            Modifier::Botch(n) if !targets => Some(n.map_or("b".to_string(), |n| format!("b{n}"))),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Success counting or a game system, other than the `number / dice` form,
/// which is classed with them but only changes the arithmetic.
fn is_system_modifier(modifier: &Modifier) -> bool {
    modifier_kind(modifier) == ModifierKind::System
        && !matches!(modifier, Modifier::NumberDividedByRoll(_))
}

/// The parser hands every modifier written after a dice operand (`+ NdS`,
/// `- NdS`, `* NdS`, `/ NdS`) to those dice. Their
/// own result is only kept where the roll has somewhere to put it: a target or
/// failure count merges into the roll's success count, and a game-system
/// operand (Alien's stress dice) is read by the roll's own system. Anywhere
/// else the modifier would be silently dropped (`6d10 + 2d10 t7` used to give a
/// plain sum), so the roll is refused with the way to write it instead.
fn validate_operand_modifiers(dice: &DiceRoll) -> Result<()> {
    let roll_counts = dice.modifiers.iter().any(Modifier::is_target);
    let roll_has_system = dice.modifiers.iter().any(is_system_modifier);
    for (operand, operator) in dice.modifiers.iter().filter_map(dice_operand) {
        let operand_text = format!("{}d{}", operand.count, operand.sides);
        let roll_text = format!("{}d{}", dice.count, dice.sides);
        let counts_failures = operand.modifiers.iter().any(Modifier::is_target);
        // A count only takes added dice, so moving the target can't save `- 2d10`,
        // and advising `+ 2d10` would turn the player's penalty into a bonus.
        if counts_failures && !matches!(operator, DiceOperator::Add) {
            return Err(if counts_own_dice(operand) {
                anyhow!(
                    "A roll that counts successes can't use `{} {operand_text}`. Roll fewer dice, or \
                     take successes off after the target, like `{roll_text} {} - 1`",
                    operator.symbol(),
                    counting_text(operand, true),
                )
            } else {
                anyhow!(
                    "A roll that counts failures or botches can't use `{} {operand_text}`. Roll fewer \
                     dice, like `4d10 {}`",
                    operator.symbol(),
                    counting_text(operand, false),
                )
            });
        }
        if !roll_counts && counts_failures && !counts_own_dice(operand) {
            return Err(anyhow!(
                "A failure or botch count after `+ {operand_text}` counts only those dice; to count \
                 every die, put it on the roll: `{roll_text} {} + {operand_text}`",
                counting_text(operand, false),
            ));
        }
        if !roll_counts && counts_own_dice(operand) {
            return Err(anyhow!(
                "A target after `+ {operand_text}` counts only those dice; to count every die, \
                 put it on the roll: `{roll_text} {} + {operand_text}`",
                counting_text(operand, true),
            ));
        }
        if !roll_has_system && operand.modifiers.iter().any(is_system_modifier) {
            return Err(anyhow!(
                "A game-system word after `{} {operand_text}` reads only those dice; write it \
                 before the `{}` to read the whole roll",
                operator.symbol(),
                operator.symbol()
            ));
        }
    }
    Ok(())
}

/// Add the success, failure and botch counts of an operand that counts its own
/// dice to the roll's. The roll's own targets run later and add to these, and
/// finalize_success_failure_calculation subtracts every failure once, so the
/// operand's successes go in before its failures were taken off.
fn merge_operand_counts(result: &mut RollResult, operand: &RollResult) -> Result<()> {
    let failures = operand.failures.unwrap_or(0);
    let gross_successes = operand
        .successes
        .unwrap_or(0)
        .checked_add(failures)
        .and_then(|gross| gross.checked_add(result.successes.unwrap_or(0)))
        .ok_or_else(result_too_large)?;
    result.successes = Some(gross_successes);
    merge_operand_failures(result, operand, &[]);
    Ok(())
}

/// An operand that counts its own dice, with the roll's `f#`/`b#` added where
/// it has none of its own. Its dice stay out of the pool the roll counts, so
/// without them the roll's 1s skipped those dice: `6d10 t7 f1 + 2d10 t7` gave 3
/// successes where 2.1.3, which counted one pool of 8, gave 1. Bonus dice are
/// more dice in the same pool, and a 1 on one cancels a success like any other.
/// An operand's own `f#`/`b#` (the D6 Legends wild die's `f1`) is left as written.
/// Inserted after the operand's target, so math written around it keeps its place.
///
/// The roll's cancel (`c`) reads the operand's dice too (apply_cancel_modifier),
/// so an operand's own `c` is dropped when the roll has one: kept, it cancelled
/// its own pair and the roll's `c` cancelled the same pair again
/// (`4wod8c + 2d10 t8 c` seed 21 gave 2 successes where `6wod8c` gives 1).
fn with_roll_failure_counts(operand: &DiceRoll, roll_modifiers: &[Modifier]) -> DiceRoll {
    let mut operand = operand.clone();
    // Before the early return: an operand without its own target kept its `c`
    // and noted that it had no failures to cancel (`4wod8c + 2d10 c`)
    if roll_modifiers.iter().any(|m| matches!(m, Modifier::Cancel)) {
        operand.modifiers.retain(|m| !matches!(m, Modifier::Cancel));
    }
    if !counts_own_dice(&operand) {
        return operand;
    }
    let has_failures = operand
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::Failure(_)));
    let has_botches = counts_botches(&operand.modifiers);
    let inherited: Vec<Modifier> = roll_modifiers
        .iter()
        .filter(|m| match m {
            Modifier::Failure(_) => !has_failures,
            Modifier::Botch(_) => !has_botches,
            _ => false,
        })
        .cloned()
        .collect();
    let after_target = operand
        .modifiers
        .iter()
        .rposition(Modifier::sets_success_count)
        .map_or(operand.modifiers.len(), |position| position + 1);
    operand
        .modifiers
        .splice(after_target..after_target, inherited);
    operand
}

/// Add an operand's failure and botch counts to the roll's; the failures come
/// off the successes once, in finalize_success_failure_calculation. A count
/// the roll makes itself (`f#`/`b#` in `counted_by_roll`) is skipped: the
/// roll's own modifier already counts any operand dice in its pool, so adding
/// the operand's count too would count the same 1s twice (`4wod8 + 2d10 f1`).
fn merge_operand_failures(
    result: &mut RollResult,
    operand: &RollResult,
    counted_by_roll: &[Modifier],
) {
    let roll_counts_failures = counted_by_roll
        .iter()
        .any(|m| matches!(m, Modifier::Failure(_)));
    if let Some(failures) = operand.failures
        && !roll_counts_failures
    {
        result.failures = Some(result.failures.unwrap_or(0) + failures);
    }
    if let Some(botches) = operand.botches
        && !counts_botches(counted_by_roll)
    {
        result.botches = Some(result.botches.unwrap_or(0) + botches);
    }
}

fn counts_botches(modifiers: &[Modifier]) -> bool {
    modifiers.iter().any(|m| matches!(m, Modifier::Botch(_)))
}

/// The note a `b#` count writes. `is_botch_note` must keep matching it.
fn botch_note(botch_count: i32, threshold: u32) -> String {
    let dice = noun(botch_count, "die", "dice");
    format!("{botch_count} {dice} botched ({threshold} or less)")
}

fn is_botch_note(note: &str) -> bool {
    note.contains(" botched (") && note.ends_with(" or less)")
}

/// Roll the dice operand of a `+2d6`-style modifier, append it to
/// `expression_parts`, and fold its dice into `result` so they show up in the
/// output. `merge_notes` carries the operand's notes (Hero System, for
/// instance) up into the parent roll. `roll_modifiers` are the parent roll's
/// own modifiers, so a failure or botch count it makes itself isn't doubled.
fn apply_dice_operand(
    result: &mut RollResult,
    expression_parts: &mut Vec<String>,
    dice_spec: &DiceRoll,
    operator: DiceOperator,
    merge_notes: bool,
    roll_modifiers: &[Modifier],
    rng: &mut impl Rng,
) -> Result<()> {
    // Same `rng` as the parent roll, so a seeded caller stays reproducible
    let operand_result =
        roll_dice_with_rng(with_roll_failure_counts(dice_spec, roll_modifiers), rng)?;

    if matches!(operator, DiceOperator::Divide) && operand_result.total == 0 {
        return Err(anyhow!(
            "Can't divide by 0: the dice you divide by rolled 0"
        ));
    }

    expression_parts.push(operator.symbol().to_string());
    expression_parts.push(format!("{}", operand_result.total));

    if merge_notes {
        // A roll with its own `b#` writes one note with the combined count, so
        // an added roll's botch note would show a second, smaller count
        // (`4d1 b1 + 2d1 b1` said "2 dice botched" and "6 dice botched")
        let roll_counts_botches = counts_botches(roll_modifiers);
        let push_advice = operand_result
            .alien_stress_level
            .map(|level| alien_push_advice(result, roll_modifiers, level));
        let push_note = |note: &String| match &push_advice {
            Some(advice) if note == ALIEN_PUSH_NOTE => format!("{ALIEN_PUSH_NOTE}: {advice}"),
            _ => note.clone(),
        };
        result.notes.extend(
            operand_result
                .notes
                .iter()
                .filter(|note| !(roll_counts_botches && is_botch_note(note)))
                .map(push_note),
        );
    }

    // Both pools get the operand dice: `individual_rolls` for display, and
    // `kept_rolls` so every total is computed from the same set of dice. An
    // operand that counted its own dice stays out of `kept_rolls`, so the
    // roll's targets don't count them a second time.
    result
        .individual_rolls
        .extend(operand_result.individual_rolls.clone());
    if counts_own_dice(dice_spec) {
        merge_operand_counts(result, &operand_result)?;
        result.self_counted_operand_rolls.extend(
            operand_result
                .kept_rolls
                .iter()
                .chain(&operand_result.self_counted_operand_rolls),
        );
    } else {
        result.kept_rolls.extend(operand_result.kept_rolls.clone());
        merge_operand_failures(result, &operand_result, roll_modifiers);
    }

    // An added operand's imploded dice come off the total with the roll's own:
    // a total rebuilt from the dice (per-die math before `b#`) kept them in, so
    // `4d1 + 2d1 i1 + 1 b1` showed 12 where its dice add up to 10. Its own
    // total already left them out, and the roll's were subtracted before this.
    if matches!(operator, DiceOperator::Add) {
        result
            .implosion_rolls
            .extend(&operand_result.implosion_rolls);
    }

    add_dice_group(result, dice_spec, &operand_result, operator.group_label());
    Ok(())
}

/// How to push an Alien roll, as the player's own roll with the push alias in
/// place of theirs. `result` holds only the base dice when the stress dice
/// merge, since they are the roll's first operand. Naming only the alias,
/// `alien4s2 + 2d6` was told to roll `alien4s2p` without the added dice (which
/// the bot's own advice for `alien4s2 + 2` suggests), and `p alien4s2` to push
/// in public. An added die with modifiers of its own isn't written back out:
/// the advice then names the alias to swap.
fn alien_push_advice(result: &RollResult, roll_modifiers: &[Modifier], level: u32) -> String {
    let word = format!("alien{}s{level}", result.individual_rolls.len());
    let is_stress = |operand: &DiceRoll| {
        operand
            .modifiers
            .iter()
            .any(|modifier| matches!(modifier, Modifier::AlienStress { .. }))
    };
    let added: Option<String> = roll_modifiers
        .iter()
        .filter_map(dice_operand)
        .filter(|(operand, _)| !is_stress(operand))
        .map(|(operand, operator)| {
            operand
                .modifiers
                .is_empty()
                .then(|| format!(" {} {}d{}", operator.symbol(), operand.count, operand.sides))
        })
        .collect();
    let Some(added) = added else {
        return format!("write `{word}p` in place of `{word}`");
    };
    let flags: String = [
        (result.private, "p "),
        (result.simple, "s "),
        (result.no_results, "nr "),
    ]
    .iter()
    .filter_map(|&(set, flag)| set.then_some(flag))
    .collect();
    format!("roll `{flags}{word}p{added}`")
}

/// How a modifier expression is built. The standard path and the path that
/// resumes after the `number / dice` special case differ only here: the
/// standard path merges a dice operand's notes and the resumed path does not.
#[derive(Debug, Clone, Copy)]
struct MathModifierRules {
    merge_operand_notes: bool,
}

const STANDARD_MATH_RULES: MathModifierRules = MathModifierRules {
    merge_operand_notes: true,
};

const POST_DIVISION_MATH_RULES: MathModifierRules = MathModifierRules {
    merge_operand_notes: false,
};

/// Build an expression from `modifiers` and evaluate it with proper precedence,
/// starting from the total already in `result`.
fn apply_modifier_expression(
    result: &mut RollResult,
    modifiers: &[Modifier],
    rules: MathModifierRules,
    rng: &mut impl Rng,
) -> Result<()> {
    let mut expression_parts = vec![format!("{}", result.total)];

    for modifier in modifiers {
        if let Some((operand, operator)) = dice_operand(modifier) {
            // On the standard path every operand's notes join the parent's:
            // modifiers after `- 2d6` apply to those dice too (`1d20 - 1d6 ie6`)
            apply_dice_operand(
                result,
                &mut expression_parts,
                operand,
                operator,
                rules.merge_operand_notes,
                modifiers,
                rng,
            )?;
        } else if let Some(op) = ArithmeticOp::from_modifier(modifier)? {
            expression_parts.push(op.symbol().to_string());
            expression_parts.push(format!("{}", op.operand()));
        }
    }

    // Evaluate the expression, left to right (see evaluate_expression)
    if expression_parts.len() > 1 {
        result.total = evaluate_expression(&expression_parts)?;
    }

    Ok(())
}

// Helper function to add dice groups, reducing duplication
fn add_dice_group(
    result: &mut RollResult,
    dice_spec: &DiceRoll,
    additional_result: &RollResult,
    modifier_type: &str,
) {
    // Combine individual_rolls (kept) + dropped_rolls to get all original dice
    let mut all_original_rolls = additional_result.individual_rolls.clone();
    all_original_rolls.extend(additional_result.dropped_rolls.clone());

    let dice_group = DiceGroup {
        _description: format!("{}d{}", dice_spec.count, dice_spec.sides),
        rolls: all_original_rolls,
        dropped_rolls: additional_result.dropped_rolls.clone(),
        modifier_type: modifier_type.to_string(),
        marvel_logo: false,
    };
    result.dice_groups.push(dice_group);

    // The operand's imploded dice come off its own dice, so they show with the
    // opposite sign when the operand is subtracted. Without them `1d20 + 2d6
    // i5` showed `[17] + [6, 5] = 23`. The parser refuses implosion on a `*`
    // or `/` operand, which this display can't group.
    if !additional_result.implosion_rolls.is_empty() {
        let sign = if modifier_type == "subtract" {
            "add"
        } else {
            "subtract"
        };
        push_dice_group(
            result,
            "imploded dice".to_string(),
            additional_result.implosion_rolls.clone(),
            sign,
        );
    }
}

// Simple expression evaluator with LEFT-TO-RIGHT evaluation (no PEMDAS)
fn evaluate_expression(parts: &[String]) -> Result<i32> {
    if parts.len() == 1 {
        return Ok(parts[0].parse()?);
    }

    // Convert to tokens
    let mut tokens = Vec::new();
    for part in parts {
        if let Ok(num) = part.parse::<i32>() {
            tokens.push(Token::Number(num));
        } else {
            match part.as_str() {
                "+" => tokens.push(Token::Plus),
                "-" => tokens.push(Token::Minus),
                "*" => tokens.push(Token::Multiply),
                "/" => tokens.push(Token::Divide),
                _ => return Err(anyhow!("Invalid token: {}", part)),
            }
        }
    }

    // Evaluate LEFT-TO-RIGHT (no precedence rules)
    apply_left_to_right_operations(&mut tokens)?;

    // Should have only one number left
    if tokens.len() == 1 {
        if let Token::Number(result) = tokens[0] {
            Ok(result)
        } else {
            Err(anyhow!("Invalid expression result"))
        }
    } else {
        Err(anyhow!("Expression did not evaluate to a single value"))
    }
}

// Helper function to apply operations strictly left-to-right
fn apply_left_to_right_operations(tokens: &mut Vec<Token>) -> Result<()> {
    // Process operations from left to right, one at a time
    while tokens.len() > 1 {
        // Find the first operator
        let mut operator_pos = None;
        for (i, token) in tokens.iter().enumerate() {
            if matches!(
                token,
                Token::Plus | Token::Minus | Token::Multiply | Token::Divide
            ) {
                operator_pos = Some(i);
                break;
            }
        }

        if let Some(op_pos) = operator_pos {
            // We need at least one number before and after the operator
            if op_pos == 0 || op_pos >= tokens.len() - 1 {
                return Err(anyhow!("Invalid expression structure"));
            }

            // Get the left operand, operator, and right operand
            if let (Token::Number(left), op, Token::Number(right)) =
                (&tokens[op_pos - 1], &tokens[op_pos], &tokens[op_pos + 1])
            {
                let result = match op {
                    Token::Plus => left.checked_add(*right),
                    Token::Minus => left.checked_sub(*right),
                    Token::Multiply => left.checked_mul(*right),
                    Token::Divide => {
                        if *right == 0 {
                            return Err(anyhow!("Cannot divide by zero"));
                        }
                        left.checked_div(*right)
                    }
                    _ => return Err(anyhow!("Unexpected token type")),
                }
                .ok_or_else(result_too_large)?;

                // Replace the three tokens (left operand, operator, right operand) with the result
                tokens[op_pos - 1] = Token::Number(result);
                tokens.remove(op_pos + 1); // Remove right operand
                tokens.remove(op_pos); // Remove operator
            } else {
                return Err(anyhow!("Invalid operands for operator"));
            }
        } else {
            // No more operators found but we still have multiple tokens
            return Err(anyhow!("Expression contains non-operator tokens"));
        }
    }

    Ok(())
}

#[derive(Debug, Clone)]
enum Token {
    Number(i32),
    Plus,
    Minus,
    Multiply,
    Divide,
}

// Special system modifiers applied after math
fn apply_special_system_modifiers(
    result: &mut RollResult,
    dice: &DiceRoll,
    rng: &mut impl Rng,
) -> Result<()> {
    // Find positions of target-based modifiers
    let target_positions = find_target_modifier_positions(&dice.modifiers);

    // Any `+ - * /`, with a number or with dice. A hand-kept list here missed
    // `*`/`/` dice, so Godbound charted `3d8 gb * 1d2` die by die, the d2
    // included, instead of converting the total as for every other math.
    let has_math_modifiers = dice
        .modifiers
        .iter()
        .any(|m| modifier_kind(m) == ModifierKind::Math);

    // Apply pre-target mathematical modifiers exactly ONCE at the beginning
    if !target_positions.is_empty() && has_math_modifiers {
        let first_target_position = target_positions[0];
        let pre_target_modifiers: Vec<Modifier> = dice.modifiers[..first_target_position]
            .iter()
            .filter(|m| is_arithmetic_modifier(m))
            .cloned()
            .collect();

        if !pre_target_modifiers.is_empty() {
            apply_pre_target_mathematical_modifiers(result, &pre_target_modifiers)?;
        }
    }

    // Track if we've applied a special system (success counting, etc.)
    let mut has_special_system = false;

    // Process modifiers in order, respecting their position relative to targets
    for modifier in dice.modifiers.iter() {
        match modifier {
            Modifier::Alien => {
                apply_alien_base_modifier(result)?;
                has_special_system = true;
            }
            Modifier::AlienStress { level, pushed } => {
                apply_alien_stress_modifier(result, *level, *pushed, rng)?;
                has_special_system = true;
            }
            // TargetWithDoubleSuccess must come BEFORE existing Target case
            Modifier::TargetWithDoubleSuccess(target, double_success_value) => {
                count_dice_with_double_success(result, *target, *double_success_value)?;
                has_special_system = true;
            }
            Modifier::ForgedDark => {
                apply_forged_dark_mechanics(result)?;
                has_special_system = true;
            }
            Modifier::ForgedDarkZero => {
                apply_forged_dark_zero_mechanics(result)?;
                has_special_system = true;
            }
            Modifier::Daggerheart => {
                apply_daggerheart_mechanics(result)?;
                has_special_system = true;
            }
            Modifier::TargetLowerWithDoubleSuccess(target, double_value) => {
                count_dice_with_target_lower_double_success(result, *target, *double_value)?;
                has_special_system = true;
            }
            Modifier::Target(value) => {
                count_dice_matching(result, |roll| roll >= *value as i32, "successes")?;
                has_special_system = true;
            }
            Modifier::TargetLower(value) => {
                count_dice_matching(result, |roll| roll <= *value as i32, "successes")?;
                has_special_system = true;
            }
            Modifier::Failure(value) => {
                if result.successes.is_none() {
                    result.successes = Some(0);
                }
                count_failures_and_subtract(result, *value)?;
            }
            Modifier::Botch(threshold) => {
                count_dice_matching(
                    result,
                    |roll| roll <= threshold.unwrap_or(1) as i32,
                    "botches",
                )?;
                let botch_count = result.botches.unwrap_or(0);
                if botch_count > 0 {
                    result
                        .notes
                        .push(botch_note(botch_count, threshold.unwrap_or(1)));
                }
            }
            Modifier::Cancel => {
                // Apply cancel modifier (10s cancel 1s for World of Darkness)
                apply_cancel_modifier(result)?;
                has_special_system = true;
            }
            // Handle all other modifiers normally...
            Modifier::Fudge => {
                apply_fudge_conversion(result)?;
            }
            Modifier::WrathGlory(difficulty, use_total, wrath_dice_count) => {
                count_wrath_glory_successes(result, *difficulty, *use_total, *wrath_dice_count)?;
                has_special_system = true;
            }
            Modifier::Godbound(straight_damage) => {
                apply_godbound_damage(result, *straight_damage, has_math_modifiers)?;
                has_special_system = true;
            }
            Modifier::HeroSystem(hero_type) => {
                apply_hero_system_calculation(result, rng, hero_type)?;
            }
            Modifier::Shadowrun(dice_count) => {
                // Here, before math reaches the success count: a critical
                // glitch is judged on the hits rolled, as it always was
                let written_pool = *dice_count as usize
                    + dice
                        .modifiers
                        .iter()
                        .filter_map(dice_operand)
                        .map(|(operand, _)| operand.count as usize)
                        .sum::<usize>();
                apply_shadowrun_critical_glitch_check(result, written_pool);
                has_special_system = true;
            }
            Modifier::CyberpunkRed => {
                apply_cyberpunk_red_mechanics(result, rng)?;
                has_special_system = true;
            }
            Modifier::CyberpunkRedDamage => {
                apply_cyberpunk_red_damage(result, rng, dice.sides)?;
            }
            Modifier::Witcher => {
                apply_witcher_mechanics(result, rng)?;
                has_special_system = true;
            }
            Modifier::CypherSystem(level) => {
                apply_cypher_system_mechanics(result, *level)?;
                has_special_system = true;
            }
            Modifier::ConanSkill(_) => {
                // Dispatched to handle_conan_skill_roll in roll_dice_with_rng
            }
            Modifier::ConanCombat(_) => {
                // Dispatched to handle_conan_combat_roll in roll_dice_with_rng
            }
            Modifier::TwoD20Test {
                target,
                focus,
                complication,
            } => {
                apply_two_d20_test(result, *target, *focus, *complication)?;
                has_special_system = true;
            }
            Modifier::VampireMasquerade5(pool_size, hunger_dice) => {
                *result = handle_vtm5_roll(dice.clone(), rng, *pool_size, *hunger_dice)?;
                return Ok(());
            }
            Modifier::LaserFeelings(_, target, roll_type) => {
                apply_laser_feelings_mechanics(result, *target, roll_type)?;
                has_special_system = true;
            }
            Modifier::WildWords(cut_count) => {
                apply_wild_words_mechanics(result, *cut_count, dice.sides)?;
                has_special_system = true;
            }
            Modifier::BrokenEmpires(..) => {
                // Dispatched to handle_broken_empires_roll in roll_dice_with_rng
            }
            Modifier::BrokenEmpiresFavor(_) => {
                return Err(anyhow!(
                    "Favor goes on a Broken Empires test, like `tbe55 favor2`"
                ));
            }
            Modifier::PlotDie => {
                apply_plot_die_conversion(result)?;
                has_special_system = true;
            }
            Modifier::Essence20(rank, specialization) => {
                apply_essence20_skill_dice(result, rng, *rank, *specialization, dice.sides)?;
            }
            Modifier::DarkestHouse(called_upon) => {
                apply_darkest_house_die(result, rng, *called_upon)?;
            }

            // Skip mathematical modifiers here - they're handled by target processing or post-target processing
            Modifier::Add(_)
            | Modifier::Subtract(_)
            | Modifier::Multiply(_)
            | Modifier::Divide(_) => {
                // These are handled either before targets or after targets
            }
            _ => {} // Other modifiers handled elsewhere
        }
    }

    // Finalize success/failure calculation after all core modifiers
    finalize_success_failure_calculation(result)?;
    // Apply mathematical modifiers that come AFTER target modifiers (to success counts)
    if has_special_system && has_math_modifiers && result.successes.is_some() {
        // Find mathematical modifiers that come after the last target modifier
        if let Some(&last_target_pos) = target_positions.last() {
            let post_target_modifiers: Vec<_> = dice.modifiers[(last_target_pos + 1)..]
                .iter()
                .filter(|m| is_arithmetic_modifier(m))
                .collect();

            if !post_target_modifiers.is_empty() {
                apply_mathematical_modifiers_to_successes_from_slice(
                    result,
                    &post_target_modifiers,
                )?;
            }
        }
    }

    // Handle other special systems (CPR, Witcher) that don't use success counting
    let has_cpr = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::CyberpunkRed));
    let has_witcher = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::Witcher));
    if (has_cpr || has_witcher) && has_math_modifiers {
        apply_mathematical_modifiers_to_cpr_total(result, dice)?;
    }

    Ok(())
}

// Helper function to sort result rolls
fn sort_result_rolls(result: &mut RollResult) {
    // Sort kept_rolls
    if !result.kept_rolls.is_empty() {
        result.kept_rolls.sort_by(|a, b| b.cmp(a)); // Sort descending by default
    }

    // Sort all dice groups' rolls as well
    for group in &mut result.dice_groups {
        group.rolls.sort_by(|a, b| b.cmp(a)); // Sort descending by default
    }
}

// Helper function to update the base group with current rolls
fn update_base_group(result: &mut RollResult) {
    if let Some(base_group) = result.dice_groups.get_mut(0) {
        // The base group lists every die that was rolled; dropped dice are
        // rendered separately (struck through) from `result.dropped_rolls`, so
        // repeating them in the group would print them twice.
        base_group.rolls = result.individual_rolls.clone();
        base_group
            .rolls
            .extend(result.dropped_rolls.iter().copied());
        base_group.dropped_rolls.clear();
    }
}

// Generic function for counting dice that match a condition
fn count_dice_matching<F>(result: &mut RollResult, condition: F, count_type: &str) -> Result<()>
where
    F: Fn(i32) -> bool,
{
    let count = result
        .kept_rolls
        .iter()
        .filter(|&&roll| condition(roll))
        .count() as i32;

    match count_type {
        "successes" => {
            result.successes = Some(result.successes.unwrap_or(0) + count);
        }
        "botches" => {
            // Adds to the count an operand merged in (merge_operand_counts)
            result.botches = Some(result.botches.unwrap_or(0) + count);
        }
        _ => {}
    }
    Ok(())
}

// Handle failures with subtraction from successes
fn count_failures_and_subtract(result: &mut RollResult, threshold: u32) -> Result<()> {
    let failures = result
        .kept_rolls
        .iter()
        .filter(|&&roll| roll <= threshold as i32)
        .count() as i32;

    result.failures = Some(result.failures.unwrap_or(0) + failures);

    // The subtraction will happen later in finalize_success_failure_calculation()

    Ok(())
}

fn count_wrath_glory_successes(
    result: &mut RollResult,
    difficulty: Option<u32>,
    use_total: bool,
    wrath_dice_count: u32,
) -> Result<()> {
    let mut wrath_dice_values = Vec::new();
    let mut has_complication = false;
    let mut has_critical = false;

    if use_total {
        // Total mode (`wngt`): the total is the result. It already holds the
        // user's math from step 4; recomputing it from the dice here dropped
        // that, so `4d6 wngt + 2` showed the dice alone.
        result.successes = None; // Don't show successes for total-based rolls

        // Check wrath dice effects (first N dice based on wrath_dice_count)
        for (_i, &die_value) in result
            .kept_rolls
            .iter()
            .enumerate()
            .take(wrath_dice_count as usize)
        {
            wrath_dice_values.push(die_value);
            if die_value == 1 {
                has_complication = true;
            }
            // Note: Glory effects don't apply to soak rolls in W&G
        }

        // Check difficulty if specified (comparing total to difficulty)
        if let Some(dn) = difficulty {
            let verdict = pass_fail_verdict(result.total >= dn as i32);
            result.notes.push(format!("Difficulty {dn}: {verdict}"));
        }

        // Only complications for soak rolls: Glory effects do not apply, so the
        // critical flag is always false here.
        add_wrath_die_notes(
            result,
            has_complication,
            false,
            &wrath_dice_values,
            wrath_dice_count,
        );
    } else {
        // Standard Wrath & Glory success counting
        let mut total_successes = 0;
        let mut icon_count = 0;
        let mut exalted_icon_count = 0;

        // Process all dice, with first N being wrath dice
        for (i, &roll) in result.kept_rolls.iter().enumerate() {
            let successes = match roll {
                1..=3 => 0, // No successes
                4..=5 => {
                    // Icons (1 success)
                    icon_count += 1;
                    1
                }
                6 => {
                    // Exalted Icons (2 successes)
                    exalted_icon_count += 1;
                    2
                }
                _ => 0, // Shouldn't happen with normal dice
            };

            total_successes += successes;

            // Check wrath dice effects (first N dice based on wrath_dice_count)
            if i < wrath_dice_count as usize {
                wrath_dice_values.push(roll);
                if roll == 1 {
                    has_complication = true;
                } else if roll == 6 {
                    has_critical = true;
                }
            }
        }

        // Set Wrath & Glory specific fields
        if !wrath_dice_values.is_empty() {
            result.wng_wrath_die = Some(wrath_dice_values[0]); // Keep for backwards compatibility
            result.wng_wrath_dice = Some(wrath_dice_values.clone()); // Store all wrath dice
        }

        result.wng_icons = Some(icon_count);
        result.wng_exalted_icons = Some(exalted_icon_count);
        result.successes = Some(total_successes);

        // Check difficulty if specified (comparing successes to difficulty)
        if let Some(dn) = difficulty {
            // The headline counts icons and exalted icons apart; this is their
            // sum, with an exalted icon worth two
            let verdict = pass_fail_verdict(total_successes >= dn as i32);
            result.notes.push(format!(
                "Difficulty {dn}: {verdict} ({total_successes} {} in all)",
                noun(total_successes, "icon", "icons")
            ));
        }

        // Add notes for wrath dice effects
        add_wrath_die_notes(
            result,
            has_complication,
            has_critical,
            &wrath_dice_values,
            wrath_dice_count,
        );
    }

    Ok(())
}

// Helper function for wrath die notes to reduce duplication
/// A pass/fail check's verdict, spelled as every system's notes spell it
fn pass_fail_verdict(passed: bool) -> &'static str {
    if passed { "**SUCCESS**" } else { "**FAILURE**" }
}

fn add_wrath_die_notes(
    result: &mut RollResult,
    has_complication: bool,
    has_critical: bool,
    wrath_dice_values: &[i32],
    _wrath_dice_count: u32,
) {
    if has_complication {
        let complication_count = wrath_dice_values.iter().filter(|&&x| x == 1).count();
        if complication_count == 1 {
            result
                .notes
                .push("Wrath die rolled 1: Complication".to_string());
        } else {
            result.notes.push(format!(
                "{complication_count} Wrath dice rolled 1: Complications"
            ));
        }
    }

    if has_critical {
        let critical_count = wrath_dice_values.iter().filter(|&&x| x == 6).count();
        if critical_count == 1 {
            result.notes.push("Wrath die rolled 6: Glory".to_string());
        } else {
            result
                .notes
                .push(format!("{critical_count} Wrath dice rolled 6: Glory"));
        }
    }
}

fn apply_godbound_damage(
    result: &mut RollResult,
    straight_damage: bool,
    has_math_modifiers: bool,
) -> Result<()> {
    if straight_damage {
        // Straight damage - use the final total (including all modifiers)
        result.godbound_damage = Some(result.total);
        result.notes.push("Straight damage, no chart".to_string());
    } else {
        if has_math_modifiers {
            // If we have mathematical modifiers, convert the final total
            let damage = convert_to_godbound_damage(result.total);
            result.godbound_damage = Some(damage);
            result
                .notes
                .push(format!("Damage chart: {} → {}", result.total, damage));
        } else {
            // If no mathematical modifiers, convert each die individually and sum
            let mut total_damage = 0;
            let mut chart_conversions = Vec::new();

            for &roll in &result.kept_rolls {
                let damage = convert_to_godbound_damage(roll);
                total_damage += damage;
                chart_conversions.push(format!("{roll} → {damage}"));
            }

            result.godbound_damage = Some(total_damage);

            // Add detailed conversion note if there are multiple dice
            if result.kept_rolls.len() > 1 {
                result.notes.push(format!(
                    "Damage chart conversions: [{}]",
                    chart_conversions.join(", ")
                ));
            } else if let Some(&roll) = result.kept_rolls.first() {
                result.notes.push(format!(
                    "Damage chart: {} → {}",
                    roll,
                    convert_to_godbound_damage(roll)
                ));
            }
        }

        result
            .notes
            .push("Damage chart: 1 or less = 0, 2-5 = 1, 6-9 = 2, 10+ = 4".to_string());
    }

    Ok(())
}

fn convert_to_godbound_damage(value: i32) -> i32 {
    match value {
        ..=1 => 0,  // 1 or less = 0 damage
        2..=5 => 1, // 2-5 = 1 damage
        6..=9 => 2, // 6-9 = 2 damage
        _ => 4,     // 10+ = 4 damage
    }
}

fn explode_dice(
    result: &mut RollResult,
    rng: &mut impl Rng,
    threshold: Option<u32>,
    dice_sides: u32,
    indefinite: bool,
    dice: &DiceRoll,
) -> Result<()> {
    let explode_on = threshold.unwrap_or(dice_sides);
    let mut explosion_count = 0;

    // Indefinite explosions (`ie`) keep scanning the dice they add, capped at
    // 100 explosions. A plain `e` scans only the dice present when it starts,
    // with no cap: each die explodes once per `e`, but a later `e` also
    // explodes the dice earlier ones added, so stacked `e`s double the pool.
    // The request's dice budget is what stops that.
    const MAX_INDEFINITE_EXPLOSIONS: usize = 100;
    let (scan_limit, max_explosions) = if indefinite {
        (usize::MAX, MAX_INDEFINITE_EXPLOSIONS)
    } else {
        (result.individual_rolls.len(), usize::MAX)
    };
    let mut i = 0;
    while i < result.individual_rolls.len().min(scan_limit) && explosion_count < max_explosions {
        if result.individual_rolls[i] >= explode_on as i32 {
            budget::charge(1)?;
            let new_roll = rng.random_range(1..=dice_sides as i32);
            result.individual_rolls.push(new_roll);
            explosion_count += 1;
        }
        i += 1;
    }

    if indefinite && explosion_count >= MAX_INDEFINITE_EXPLOSIONS {
        result
            .notes
            .push("Stopped after 100 explosions".to_string());
    }

    if explosion_count > 0 {
        add_explosion_notes(
            result,
            explosion_count,
            dice_sides,
            explode_on,
            indefinite,
            dice,
        );
    }

    Ok(())
}

// Helper function for explosion notes
fn add_explosion_notes(
    result: &mut RollResult,
    explosion_count: usize,
    _dice_sides: u32,
    _explode_on: u32,
    _indefinite: bool,
    dice: &DiceRoll,
) {
    // Check if this is explicitly a Dark Heresy roll
    let is_dark_heresy = dice
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::DarkHeresy));

    if is_dark_heresy {
        // Dark Heresy righteous fury
        if explosion_count == 1 {
            result
                .notes
                .push("⚔️ **RIGHTEOUS FURY!** A natural 10".to_string());
        } else {
            result.notes.push(format!(
                "⚔️ **RIGHTEOUS FURY!** {explosion_count} natural 10s"
            ));
        }
    } else {
        // Generic exploding dice message for all other systems
        if explosion_count == 1 {
            result.notes.push("1 die exploded".to_string());
        } else {
            result
                .notes
                .push(format!("{explosion_count} dice exploded"));
        }
    }
}

// Imploding dice: the mirror of `explode_dice`. Every original die at or below
// the threshold rolls one extra die whose value is *subtracted* from the total.
// Imploded dice never chain, and they are deliberately kept out of
// `individual_rolls`/`kept_rolls` so keep/drop and target counting ignore them.
fn implode_dice(
    result: &mut RollResult,
    rng: &mut impl Rng,
    threshold: Option<u32>,
    dice_sides: u32,
    original_dice_count: usize,
) -> Result<()> {
    let implode_on = threshold.unwrap_or(1);
    let considered = original_dice_count.min(result.individual_rolls.len());

    let triggered = result.individual_rolls[..considered]
        .iter()
        .filter(|&&roll| roll <= implode_on as i32)
        .count();
    budget::charge(triggered as u64)?;
    let imploded: Vec<i32> = (0..triggered)
        .map(|_| rng.random_range(1..=dice_sides as i32))
        .collect();

    if imploded.is_empty() {
        return Ok(());
    }

    result.notes.push(if imploded.len() == 1 {
        "1 die imploded".to_string()
    } else {
        format!("{} dice imploded", imploded.len())
    });

    push_dice_group(
        result,
        "imploded dice".to_string(),
        imploded.clone(),
        "subtract",
    );

    result.implosion_rolls.extend(imploded);

    Ok(())
}

// Drop the `count` lowest dice. Dropping every die keeps the highest one, unless
// only one was rolled
fn drop_dice(result: &mut RollResult, count: usize) -> Result<()> {
    let to_drop = drop_count(result.individual_rolls.len(), count);
    if to_drop > 0 {
        drop_lowest_dice(result, to_drop);
    }
    Ok(())
}

/// How many of `available` dice a `d{count}` drops: never all of them, unless
/// only one die is left (`d0` drops none).
fn drop_count(available: usize, count: usize) -> usize {
    if count < available {
        count
    } else if available > 1 {
        available - 1
    } else {
        available
    }
}

// Mirror of drop_dice for the highest dice, used by disadvantage
fn drop_highest_dice(result: &mut RollResult, count: usize) {
    drop_first_ranked_dice(result, count, |&(i, roll)| (std::cmp::Reverse(roll), i));
}

fn drop_lowest_dice(result: &mut RollResult, count: usize) {
    drop_first_ranked_dice(result, count, |&(i, roll)| (roll, i));
}

/// The `count` dice that come first by `key`, in no particular order. The key
/// ends with the die's position, so of equal dice the earliest is chosen. A
/// partial select, not a sort: keeps and drops stack ~300 deep on a
/// 50,000-die pool, and a full sort per `d1` took over a second in debug.
fn first_ranked_dice<K: Ord>(
    result: &RollResult,
    count: usize,
    key: impl Fn(&(usize, i32)) -> K,
) -> Vec<(usize, i32)> {
    let mut ranked = indexed_rolls(result);
    if count < ranked.len() {
        ranked.select_nth_unstable_by_key(count, key);
        ranked.truncate(count);
    }
    ranked
}

/// Drop the `count` dice that come first by `key`, listing them in
/// `dropped_rolls` in that order and keeping the rest in roll order. One pass:
/// removing them one by one shifted the pool per die, 85 ms for `d31998`.
fn drop_first_ranked_dice<K: Ord>(
    result: &mut RollResult,
    count: usize,
    key: impl Fn(&(usize, i32)) -> K,
) {
    let mut dropped = first_ranked_dice(result, count, &key);
    dropped.sort_unstable_by_key(key);
    result
        .dropped_rolls
        .extend(dropped.iter().map(|&(_, roll)| roll));
    let mut drop = index_mask(
        result.individual_rolls.len(),
        dropped.iter().map(|&(i, _)| i),
    );
    result
        .individual_rolls
        .retain(|_| !drop.next().unwrap_or(false));
}

/// `true` at each of `indices`, as an iterator over every position up to `len`.
fn index_mask(len: usize, indices: impl IntoIterator<Item = usize>) -> std::vec::IntoIter<bool> {
    let mut mask = vec![false; len];
    for i in indices {
        mask[i] = true;
    }
    mask.into_iter()
}

// Keep the `count` highest (or lowest) dice and drop the rest
fn keep_dice(result: &mut RollResult, count: usize, keep_low: bool) -> Result<()> {
    if count >= result.individual_rolls.len() {
        return Ok(()); // Keep all dice
    }

    // Validate that count > 0
    if count == 0 {
        return Err(anyhow!("Keep at least 1 die, like `k1`"));
    }

    // Keep the specified number of dice (the earliest of equal dice first),
    // drop the rest
    let kept = if keep_low {
        first_ranked_dice(result, count, |&(i, roll)| (roll, i))
    } else {
        first_ranked_dice(result, count, |&(i, roll)| (std::cmp::Reverse(roll), i))
    };
    let kept_indices: Vec<usize> = kept.iter().map(|&(i, _)| i).collect();

    partition_kept_dice(result, &kept_indices);
    Ok(())
}

/// Pair each die with its position in the roll, so a keep/drop decision made on
/// sorted values can be applied back in the order the dice were rolled.
fn indexed_rolls(result: &RollResult) -> Vec<(usize, i32)> {
    result
        .individual_rolls
        .iter()
        .enumerate()
        .map(|(i, &roll)| (i, roll))
        .collect()
}

/// Keep the dice at `kept_indices` in roll order and move the rest to
/// `dropped_rolls`, where they render struck through. A mask, not a search of
/// `kept_indices` per die: keeps stack ~300 deep in one request, and pool ×
/// kept per keep made `500d6 e1 e1 e1 e1 e1 e1 k31999 k31998 …` cost 10 s.
fn partition_kept_dice(result: &mut RollResult, kept_indices: &[usize]) {
    let kept = index_mask(result.individual_rolls.len(), kept_indices.iter().copied());
    let mut new_rolls = Vec::with_capacity(kept_indices.len());
    for (&roll, keep) in result.individual_rolls.iter().zip(kept) {
        if keep {
            new_rolls.push(roll);
        } else {
            result.dropped_rolls.push(roll);
        }
    }

    result.individual_rolls = new_rolls;
}

/// Which dice trigger a reroll: `r`/`ir` reroll a die at or below the
/// threshold, `rg`/`irg` one at or above it, `rx`/`irx` one showing exactly it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RerollDirection {
    AtOrBelow,
    AtOrAbove,
    Exactly,
}

impl RerollDirection {
    fn triggers(self, roll: i32, threshold: u32) -> bool {
        match self {
            Self::AtOrBelow => roll <= threshold as i32,
            Self::AtOrAbove => roll >= threshold as i32,
            Self::Exactly => roll == threshold as i32,
        }
    }
}

/// What a reroll modifier asks for. `indefinite` (the `i` forms) keeps
/// rerolling a die until it stops triggering; otherwise each die rerolls once.
#[derive(Debug, Clone, Copy)]
struct RerollRule {
    threshold: u32,
    direction: RerollDirection,
    indefinite: bool,
}

impl RerollRule {
    fn from_modifier(modifier: &Modifier) -> Option<Self> {
        let (threshold, direction, indefinite) = match modifier {
            Modifier::Reroll(t) => (*t, RerollDirection::AtOrBelow, false),
            Modifier::RerollIndefinite(t) => (*t, RerollDirection::AtOrBelow, true),
            Modifier::RerollGreater(t) => (*t, RerollDirection::AtOrAbove, false),
            Modifier::RerollGreaterIndefinite(t) => (*t, RerollDirection::AtOrAbove, true),
            Modifier::RerollExact(t) => (*t, RerollDirection::Exactly, false),
            Modifier::RerollExactIndefinite(t) => (*t, RerollDirection::Exactly, true),
            _ => return None,
        };
        Some(Self {
            threshold,
            direction,
            indefinite,
        })
    }
}

fn reroll_dice(
    result: &mut RollResult,
    rng: &mut impl Rng,
    rule: RerollRule,
    dice_sides: u32,
) -> Result<()> {
    let mut total_rerolls = 0;
    let max_total_rerolls = 100;

    for i in 0..result.individual_rolls.len() {
        let mut rerolls_for_this_die = 0;
        let max_rerolls_per_die = if rule.indefinite { 100 } else { 1 };

        while rule
            .direction
            .triggers(result.individual_rolls[i], rule.threshold)
            && rerolls_for_this_die < max_rerolls_per_die
            && total_rerolls < max_total_rerolls
        {
            budget::charge(1)?;
            result.individual_rolls[i] = rng.random_range(1..=dice_sides as i32);
            rerolls_for_this_die += 1;
            total_rerolls += 1;

            if !rule.indefinite {
                break;
            }
        }
    }

    // Add single summary note if any rerolls happened
    if total_rerolls > 0 {
        if total_rerolls == 1 {
            result.notes.push("1 die rerolled".to_string());
        } else {
            result.notes.push(format!("{total_rerolls} dice rerolled"));
        }
    }

    // Safety check note
    if total_rerolls >= max_total_rerolls {
        result.notes.push("Stopped after 100 rerolls".to_string());
    }

    Ok(())
}

// Hero System calculation function
fn apply_hero_system_calculation(
    result: &mut RollResult,
    rng: &mut impl Rng,
    hero_type: &HeroSystemType,
) -> Result<()> {
    match hero_type {
        HeroSystemType::Normal => {
            // STUN = raw dice total including any pip bonus (+1 modifier).
            // Math modifiers run before this function, so result.total already
            // includes pip bonuses. This is correct — pips add to STUN.
            let stun_damage = result.total;
            let mut body_damage: i32 = 0;

            // Calculate BODY from each dice group.
            // The base group rolls d6s (dice.sides == 6); AddDice groups roll d3s (sides == 3).
            // A pip bonus (+1) never contributes BODY and is handled via Add modifiers, not dice groups.
            for group in &result.dice_groups {
                let is_d3 = group._description.contains("d3");

                for &roll in &group.rolls {
                    let body = if is_d3 {
                        match roll {
                            3 => 1,
                            2 => i32::from(rng.random_bool(0.5)),
                            _ => 0, // roll of 1
                        }
                    } else {
                        // d6
                        match roll {
                            6 => 2,
                            1 => 0,
                            _ => 1, // 2-5
                        }
                    };
                    body_damage += body;
                }
            }
            // Normal damage - just use the total as-is
            result.notes.push(format!(
                "Normal damage: {body_damage} BODY, {stun_damage} STUN"
            ));
        }
        HeroSystemType::Killing => {
            // Killing damage: BODY = dice total, STUN = BODY × STUN Multiplier.
            // 5th Edition rolls 1d6-1 for the multiplier with a minimum of 1;
            // the 1d3 multiplier belongs to 6th Edition, not this one.
            let body_damage = result.total;
            let stun_multiplier = (rng.random_range(1..=6) - 1).max(1);
            let stun_damage = body_damage
                .checked_mul(stun_multiplier)
                .ok_or_else(result_too_large)?;

            result.notes.push(format!(
                "Killing damage: {body_damage} BODY, {stun_damage} STUN (×{stun_multiplier})"
            ));

            // Override the total to show STUN damage (more commonly used)
            result.total = stun_damage;
        }
        HeroSystemType::Hit => {
            // Ensure to-hit notation is always added
            result
                .notes
                .push("Hits on 11 + OCV - DCV or less".to_string());
        }
    }

    Ok(())
}

fn apply_fudge_conversion(result: &mut RollResult) -> Result<()> {
    let mut symbols = Vec::new();
    let mut fudge_total = 0;

    for &roll in &result.kept_rolls {
        let (symbol, value) = match roll {
            1 => ("-", -1), // Minus
            2 => (" ", 0),  // Blank
            3 => ("+", 1),  // Plus
            _ => return Err(anyhow!("Invalid Fudge die value: {}", roll)),
        };
        symbols.push(symbol.to_string());
        fudge_total += value;
    }

    result.fudge_symbols = Some(symbols);

    let original_dice_total: i32 = result.kept_rolls.iter().sum();
    let fudge_adjustment = fudge_total - original_dice_total;
    result.total = result
        .total
        .checked_add(fudge_adjustment)
        .ok_or_else(result_too_large)?;

    Ok(())
}

fn apply_mathematical_modifiers_to_successes_from_slice(
    result: &mut RollResult,
    modifiers: &[&Modifier],
) -> Result<()> {
    for modifier in modifiers {
        // `/0` is still rejected on a roll with no success count, so the error
        // does not depend on what the dice happened to produce.
        if let Some(op) = ArithmeticOp::from_modifier(modifier)?
            && let Some(successes) = result.successes.as_mut()
        {
            op.apply(successes)?;
        }
    }
    Ok(())
}

/// One die rolled with explosions: every face rolled, and the values callers
/// derive from them. Bundled together so a caller needs one line, not four.
struct ExplodingDie {
    rolls: Vec<i32>,
    total: i32,
    explosions: usize,
}

/// Roll one die of `sides` sides, rolling again each time it comes up at its
/// maximum. Capped at 100 explosions so a pathological RNG cannot spin forever.
fn roll_exploding_die(rng: &mut impl Rng, sides: u32) -> ExplodingDie {
    let max = sides as i32;
    let mut rolls = vec![rng.random_range(1..=max)];
    let mut explosions = 0;
    while rolls.last().copied().unwrap_or(0) >= max && explosions < 100 {
        rolls.push(rng.random_range(1..=max));
        explosions += 1;
    }
    ExplodingDie {
        total: rolls.iter().sum(),
        explosions,
        rolls,
    }
}

/// Append a dice group for display. The `DiceGroup` literal is otherwise
/// repeated verbatim in every system handler that shows more than one pool.
fn push_dice_group(
    result: &mut RollResult,
    description: String,
    rolls: Vec<i32>,
    modifier_type: &str,
) {
    result.dice_groups.push(DiceGroup {
        _description: description,
        rolls,
        dropped_rolls: Vec::new(),
        modifier_type: modifier_type.to_string(),
        marvel_logo: false,
    });
}

/// Mark the group just pushed as a Marvel group, so its `-1` die shows the logo.
fn mark_marvel_logo_group(result: &mut RollResult) {
    if let Some(group) = result.dice_groups.last_mut() {
        group.marvel_logo = true;
    }
}

fn handle_savage_worlds_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let mut result = RollResult::from_dice(&dice);

    // Find the Savage Worlds modifier
    let trait_sides = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::SavageWorlds(sides) = m {
                Some(*sides)
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("Expected Savage Worlds modifier"))?;

    // Trait die explodes on its own maximum, wild die is always a d6
    let trait_die = roll_exploding_die(rng, trait_sides);
    let wild_die = roll_exploding_die(rng, 6);
    let (trait_total, wild_total) = (trait_die.total, wild_die.total);
    let (trait_explosions, wild_explosions) = (trait_die.explosions, wild_die.explosions);

    // Create dice groups for display
    push_dice_group(
        &mut result,
        format!("1d{trait_sides} ie{trait_sides}"),
        trait_die.rolls.clone(),
        "trait",
    );
    push_dice_group(
        &mut result,
        "1d6 ie6".to_string(),
        wild_die.rolls.clone(),
        "wild",
    );

    // Add all rolls to individual_rolls for display
    result.individual_rolls.extend(trait_die.rolls);
    result.individual_rolls.extend(wild_die.rolls);

    // Keep the highest total (trait vs wild)
    let base_result = if trait_total >= wild_total {
        result.kept_rolls = vec![trait_total];
        trait_total
    } else {
        result.kept_rolls = vec![wild_total];
        wild_total
    };

    result.total = base_result;

    // NOW apply mathematical modifiers to the Savage Worlds result
    apply_modifier_expression(&mut result, &dice.modifiers, STANDARD_MATH_RULES, rng)?;

    // Check for Snake Eyes (both dice show natural 1)
    let trait_natural = result.dice_groups[0].rolls.first().copied().unwrap_or(0);
    let wild_natural = result.dice_groups[1].rolls.first().copied().unwrap_or(0);

    if trait_natural == 1 && wild_natural == 1 {
        result
            .notes
            .push("🐍 **SNAKE EYES!** Critical Failure - both dice rolled 1".to_string());
    }

    // Add explanatory notes
    if trait_total > wild_total {
        result.notes.push(format!(
            "Trait die (d{trait_sides}) kept: {trait_total} beats Wild die (d6): {wild_total}"
        ));
    } else if wild_total > trait_total {
        result.notes.push(format!(
            "Wild die (d6) kept: {wild_total} beats Trait die (d{trait_sides}): {trait_total}"
        ));
    } else {
        result.notes.push(format!(
            "Tie: both Trait die (d{trait_sides}) and Wild die (d6) rolled {trait_total}"
        ));
    }

    // Add explosion notes if any occurred
    if trait_explosions > 0 {
        result.notes.push(format!(
            "Trait die exploded {trait_explosions} {}",
            noun(trait_explosions, "time", "times")
        ));
    }
    if wild_explosions > 0 {
        result.notes.push(format!(
            "Wild die exploded {wild_explosions} {}",
            noun(wild_explosions, "time", "times")
        ));
    }

    Ok(result)
}

fn handle_d6_system_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let mut result = RollResult::from_dice(&dice);

    // Find the D6 System modifier
    let count = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::D6System(count) = m {
                Some(*count)
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("Expected D6 System modifier"))?;

    // Only the `1d1` placeholder was charged, so 100 `+ 1d1 d6s500` operands
    // drew 50,000 dice outside the request budget
    budget::charge(u64::from(count))?;

    // Roll base dice (non-exploding)
    let mut base_rolls = Vec::new();
    for _ in 0..count {
        base_rolls.push(rng.random_range(1..=6));
    }
    let base_total: i32 = base_rolls.iter().sum();

    // Roll wild die (exploding on 6)
    let wild_die = roll_exploding_die(rng, 6);
    let (wild_total, wild_explosions) = (wild_die.total, wild_die.explosions);

    // Create dice groups for display
    push_dice_group(
        &mut result,
        format!("{count}d6"),
        base_rolls.clone(),
        "base",
    );
    push_dice_group(
        &mut result,
        "1d6 ie6".to_string(),
        wild_die.rolls.clone(),
        "add",
    );

    // Add all rolls to individual_rolls and kept_rolls
    result.individual_rolls.extend(base_rolls);
    result.individual_rolls.extend(wild_die.rolls);
    result.kept_rolls = result.individual_rolls.clone();

    // Pips (`d6s5+2`) arrive as ordinary Add/Subtract modifiers
    result.total = base_total + wild_total;
    apply_modifier_expression(&mut result, &dice.modifiers, STANDARD_MATH_RULES, rng)?;

    // Add notes
    if wild_explosions > 0 {
        result.notes.push(format!(
            "Wild die exploded {wild_explosions} {}",
            noun(wild_explosions, "time", "times")
        ));
    }

    Ok(result)
}

/// The pool is the dice written: the `sr#` count plus every `+ 2d6` operand's
/// count. The `sr#` count alone left `sr6 + 2d6` comparing eight dice's 1s
/// against half of six. Dice an explosion adds (`sr6 e6`) don't grow the pool,
/// as in 2.1.3, but their 1s count. The 1s include added dice that carry their
/// own target (`sr6 + 2d6 t5`), which stay out of `kept_rolls`.
/// The note says "hits rolled": it is judged before math, so `sr6 + 1` shows
/// 1 success next to a critical glitch without contradicting it.
fn apply_shadowrun_critical_glitch_check(result: &mut RollResult, written_pool: usize) {
    let ones_count = result
        .kept_rolls
        .iter()
        .chain(&result.self_counted_operand_rolls)
        .filter(|&&roll| roll == 1)
        .count();

    // More than half the dice pool showing 1s is a glitch; with no successes
    // it is a critical glitch
    let half_dice_pool = written_pool / 2;

    if ones_count > half_dice_pool {
        // Critical glitch detected
        if let Some(successes) = result.successes {
            if successes == 0 {
                result.notes.push(
                    "💀 **CRITICAL GLITCH!** More than half the dice are 1s, and no hits"
                        .to_string(),
                );
            } else {
                result
                    .notes
                    .push("⚠️ **GLITCH!** More than half the dice are 1s".to_string());
            }
        } else {
            result
                .notes
                .push("💀 **CRITICAL GLITCH!** More than half the dice are 1s".to_string());
        }
    }
}

/// Collapse a Marvel edge/trouble batch into one note, so a large pool does not
/// bury the roll under one line per reroll.
fn push_marvel_reroll_note(result: &mut RollResult, kind: &str, count: i32, details: &[String]) {
    if count == 1 {
        result
            .notes
            .push(format!("{kind} 1: Rerolled {}", details[0]));
    } else {
        result.notes.push(format!(
            "{kind} rerolls: {}",
            details
                .iter()
                .enumerate()
                .map(|(i, detail)| format!("#{}: {}", i + 1, detail))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
}

/// Position of the Marvel die among the three d616 dice.
const MARVEL_DIE: usize = 1;

#[derive(Clone, Copy, PartialEq)]
enum MarvelReroll {
    /// Reroll the lowest die (the first, on a tie) and keep the better result
    Edge,
    /// Reroll the best die (the M, else the last highest) and keep the worse
    Trouble,
}

/// "An M is always considered to be the best die number": an M outranks a
/// plain 6 when choosing and comparing dice, while still totalling 6.
fn marvel_rank(value: i32, logo: bool) -> i32 {
    value * 2 + i32::from(logo)
}

fn marvel_face(value: i32, logo: bool) -> String {
    if logo {
        "M".to_string()
    } else {
        value.to_string()
    }
}

/// Apply one edge or trouble to `dice` and describe it for the notes. Each
/// reroll sees the dice as they stand, so stacked troubles take the M first and
/// then the best die left ("2 M 5 ... reroll the M ... For their second
/// trouble, they have to reroll the 5").
fn marvel_reroll(
    dice: &mut [i32; 3],
    marvel_logo: &mut bool,
    kind: MarvelReroll,
    rng: &mut impl Rng,
) -> String {
    let rank_at = |dice: &[i32; 3], i: usize| marvel_rank(dice[i], i == MARVEL_DIE && *marvel_logo);
    let index = (1..dice.len()).fold(0, |chosen, i| {
        let (candidate, current) = (rank_at(dice, i), rank_at(dice, chosen));
        let take = match kind {
            MarvelReroll::Edge => candidate < current,
            MarvelReroll::Trouble => candidate >= current,
        };
        if take { i } else { chosen }
    });
    let old_logo = index == MARVEL_DIE && *marvel_logo;
    let old_value = dice[index];

    let raw = rng.random_range(1..=6);
    let new_logo = index == MARVEL_DIE && raw == 1;
    let new_value = if new_logo { 6 } else { raw };

    let (old_rank, new_rank) = (
        marvel_rank(old_value, old_logo),
        marvel_rank(new_value, new_logo),
    );
    let replace = match kind {
        MarvelReroll::Edge => new_rank > old_rank,
        MarvelReroll::Trouble => new_rank < old_rank,
    };
    let (old_face, new_face) = (
        marvel_face(old_value, old_logo),
        marvel_face(new_value, new_logo),
    );
    if replace {
        dice[index] = new_value;
        if index == MARVEL_DIE {
            *marvel_logo = new_logo;
        }
        format!("{old_face} → {new_face}")
    } else {
        format!("{old_face} → {new_face} (kept {old_face})")
    }
}

fn handle_marvel_multiverse_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let mut result = RollResult::from_dice(&dice);

    // Find the Marvel Multiverse modifier
    let (edges, troubles) = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::MarvelMultiverse(e, t) = m {
                Some((*e, *t))
            } else {
                None
            }
        })
        .unwrap_or((0, 0));

    // Roll initial 3d6 (treating middle die as Marvel die)
    let regular_die_1 = rng.random_range(1..=6);
    let mut marvel_die = rng.random_range(1..=6);
    let regular_die_2 = rng.random_range(1..=6);

    // Track if Marvel die is showing Marvel logo (1)
    let is_marvel_fantastic = marvel_die == 1;

    // Create initial dice group showing initial roll with Marvel symbol
    let initial_rolls = vec![regular_die_1, marvel_die, regular_die_2];
    let initial_display_rolls: Vec<i32> = initial_rolls
        .iter()
        .enumerate()
        .map(|(i, &roll)| {
            if i == 1 && roll == 1 {
                -1 // Show Marvel symbol in initial roll
            } else {
                roll
            }
        })
        .collect();

    push_dice_group(
        &mut result,
        "3d6 Marvel Multiverse".to_string(),
        initial_display_rolls,
        "base",
    );
    mark_marvel_logo_group(&mut result);

    // Store individual rolls for processing
    result.individual_rolls = initial_rolls.clone();

    // The Marvel die is final_rolls[MARVEL_DIE]. Its logo counts as 6 and makes
    // the roll Fantastic ("Count the Marvel die as a 6 instead of a 1"), on a
    // reroll too: the rulebook's edge example rerolls the Marvel die "in the
    // hopes of getting a 6 or an M". A trouble that rerolls the M lower replaces
    // it ("They roll 6 M 5 ... reroll the M ... now 6 2 5"), so the M shown and
    // the Fantastic note follow the final die, not the first roll.
    let mut marvel_logo = is_marvel_fantastic;
    if marvel_logo {
        marvel_die = 6;
    }
    let mut final_rolls = [regular_die_1, marvel_die, regular_die_2];

    // "if the action check comes up 6 M 6, that's an ultimate Fantastic
    // success, and it automatically succeeds. Ignore any trouble at that point."
    let ultimate_fantastic = marvel_logo && regular_die_1 == 6 && regular_die_2 == 6;

    // Add edge/trouble count notes that tests expect - but only if there are edges/troubles
    if edges > 0 {
        result.notes.push(format!(
            "{} edge{}",
            edges,
            if edges == 1 { "" } else { "s" }
        ));
    }
    if troubles > 0 {
        result.notes.push(format!(
            "{} trouble{}",
            troubles,
            if troubles == 1 { "" } else { "s" }
        ));
    }

    if edges > 0 {
        let edge_details: Vec<String> = (0..edges)
            .map(|_| marvel_reroll(&mut final_rolls, &mut marvel_logo, MarvelReroll::Edge, rng))
            .collect();
        push_marvel_reroll_note(&mut result, "Edge", edges, &edge_details);
    }

    if troubles > 0 && !ultimate_fantastic {
        let trouble_details: Vec<String> = (0..troubles)
            .map(|_| {
                marvel_reroll(
                    &mut final_rolls,
                    &mut marvel_logo,
                    MarvelReroll::Trouble,
                    rng,
                )
            })
            .collect();
        push_marvel_reroll_note(&mut result, "Trouble", troubles, &trouble_details);
    }

    // Checked again on the final dice: an edge can turn `6 M 3` into 6 M 6.
    // Troubles only ever lower dice, and edges and troubles cancel before
    // rolling, so whether troubles were skipped still rests on the first roll.
    let final_ultimate = marvel_logo && final_rolls[0] == 6 && final_rolls[2] == 6;
    if final_ultimate {
        let ignored = if troubles > 0 {
            "; trouble ignored"
        } else {
            ""
        };
        result.notes.insert(
            0,
            format!("Ultimate Fantastic! 6 M 6 automatically succeeds{ignored}"),
        );
    } else if marvel_logo {
        result.notes.insert(
            0,
            "Fantastic! Marvel die rolled Marvel symbol, counts as 6".to_string(),
        );
    }

    // Create result dice group with proper Marvel symbol display
    let final_display_rolls: Vec<i32> = final_rolls
        .iter()
        .enumerate()
        .map(|(i, &roll)| {
            if i == MARVEL_DIE && marvel_logo {
                -1 // Use -1 to represent Marvel symbol for display
            } else {
                roll
            }
        })
        .collect();

    push_dice_group(
        &mut result,
        "3d6 Marvel Multiverse result".to_string(),
        final_display_rolls,
        "result",
    );
    mark_marvel_logo_group(&mut result);

    // Calculate total
    result.total = final_rolls.iter().sum::<i32>();

    // The shared expression path, not apply_arithmetic_modifiers: that one
    // knows only numbers, so `mm + 1d6` never rolled the d6. Both evaluate
    // left to right, so number-only Marvel rolls are unchanged.
    apply_modifier_expression(&mut result, &dice.modifiers, STANDARD_MATH_RULES, rng)?;

    Ok(result)
}

/// One Essence20 skill rank as rolled: the dice it is made of and their total.
struct Essence20RankRoll {
    count: u32,
    sides: u32,
    rolls: Vec<i32>,
    total: i32,
}

impl Essence20RankRoll {
    fn label(&self) -> String {
        if self.count == 1 {
            format!("d{}", self.sides)
        } else {
            format!("{}d{}", self.count, self.sides)
        }
    }

    /// A rank scores a critical success when every die in it shows its maximum.
    /// This includes the d2 — Renegade counts a maximum on *any* skill die, so
    /// a small skill die is a boon rather than a penalty.
    fn is_critical(&self) -> bool {
        self.total == (self.count * self.sides) as i32
    }
}

/// Essence20 skill dice: roll the character's skill rank and add it to the d20.
///
/// With a specialization the character also rolls every *lower* rank and keeps
/// the single highest result; the ranks that lost are shown struck through.
/// Any rank that comes up all-maximum is a critical success, so a lower rank is
/// worth watching even when a bigger one supplies the total.  The d20 is not a
/// skill die and so cannot crit — a natural 20 is reported on its own.
fn apply_essence20_skill_dice(
    result: &mut RollResult,
    rng: &mut impl Rng,
    rank: u32,
    specialization: bool,
    base_sides: u32,
) -> Result<()> {
    let highest_rank = rank as usize; // validated 1..=ESSENCE20_RANKS.len() by the parser
    let lowest_rank = if specialization { 1 } else { highest_rank };

    // Rolled highest rank first, so a tie on totals keeps the larger die
    let mut rolled: Vec<Essence20RankRoll> = Vec::new();
    for rank_number in (lowest_rank..=highest_rank).rev() {
        let (count, sides) = ESSENCE20_RANKS[rank_number - 1];
        let rolls: Vec<i32> = (0..count)
            .map(|_| rng.random_range(1..=sides as i32))
            .collect();
        let total = rolls.iter().sum();
        rolled.push(Essence20RankRoll {
            count,
            sides,
            rolls,
            total,
        });
    }

    let mut kept = 0;
    for (index, rank_roll) in rolled.iter().enumerate() {
        if rank_roll.total > rolled[kept].total {
            kept = index;
        }
    }

    result.total = result
        .total
        .checked_add(rolled[kept].total)
        .ok_or_else(result_too_large)?;

    let discarded: Vec<i32> = rolled
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != kept)
        .flat_map(|(_, rank_roll)| rank_roll.rolls.iter().copied())
        .collect();

    result.dice_groups.push(DiceGroup {
        _description: rolled[kept].label(),
        rolls: rolled[kept].rolls.clone(),
        dropped_rolls: discarded,
        modifier_type: "add".to_string(),
        marvel_logo: false,
    });

    let critical_ranks: Vec<String> = rolled
        .iter()
        .filter(|rank_roll| rank_roll.is_critical())
        .map(|rank_roll| rank_roll.label())
        .collect();

    if !critical_ranks.is_empty() {
        result.notes.push(format!(
            "💥 **CRITICAL SUCCESS!** Maximum rolled on {}",
            critical_ranks.join(", ")
        ));
    }

    if base_sides == 20 && result.kept_rolls.contains(&20) {
        result
            .notes
            .push("🎯 **Natural 20** on the d20".to_string());
    }

    if specialization {
        let ladder: Vec<String> = rolled
            .iter()
            .map(|rank_roll| rank_roll.label())
            .collect::<Vec<_>>();
        result.notes.push(format!(
            "Specialization: kept {} ({}) — highest of {}",
            rolled[kept].label(),
            rolled[kept].total,
            ladder.join(", ")
        ));
    }

    Ok(())
}

fn apply_cyberpunk_red_mechanics(result: &mut RollResult, rng: &mut impl Rng) -> Result<()> {
    // CPR only works with exactly 1d10
    if result.individual_rolls.len() != 1 {
        return Err(anyhow!("Cyberpunk Red rolls one d10: write `cpr`"));
    }

    let original_roll = result.individual_rolls[0];
    let mut total_result = original_roll;
    let mut additional_rolls = Vec::new();
    let mut explosion_notes = Vec::new();

    match original_roll {
        10 => {
            // Critical Success: Roll another d10 and add it
            let additional_roll = rng.random_range(1..=10);
            additional_rolls.push(additional_roll);
            total_result += additional_roll;
            explosion_notes.push(format!(
                "💥 **CRITICAL SUCCESS!** Rolled 10, added {additional_roll}"
            ));
        }
        1 => {
            // Critical Failure: Roll another d10 and subtract it
            let additional_roll = rng.random_range(1..=10);
            // Stored positive: the dice group carrying these rolls is already
            // typed "subtract", which renders the minus sign. Storing a negative
            // here printed "- [-3]" and, for a subtracted 1, collided with the
            // `-1` Marvel-logo sentinel in `format_dice_groups`.
            additional_rolls.push(additional_roll);
            total_result -= additional_roll;
            explosion_notes.push(format!(
                "💀 **CRITICAL FAILURE!** Rolled 1, subtracted {additional_roll}"
            ));
        }
        _ => {
            // Normal roll, no explosion
        }
    }

    finalize_d10_explosion(
        result,
        original_roll,
        &additional_rolls,
        total_result,
        explosion_notes,
    );

    Ok(())
}

/// Fold an exploded d10 (Cyberpunk Red, Witcher) back into `result`: the base
/// die and the dice it exploded into render as two groups, and the running
/// total becomes the single kept value.
fn finalize_d10_explosion(
    result: &mut RollResult,
    original_roll: i32,
    additional_rolls: &[i32],
    total_result: i32,
    explosion_notes: Vec<String>,
) {
    if !additional_rolls.is_empty() {
        let exploded_up = original_roll == 10;
        let (tail, tail_type) = if exploded_up {
            ("Critical Success", "add")
        } else {
            ("Critical Failure", "subtract")
        };

        // These two groups replace whatever the roll had shown
        result.dice_groups.clear();
        push_dice_group(result, "1d10".to_string(), vec![original_roll], "base");
        push_dice_group(
            result,
            tail.to_string(),
            additional_rolls.to_vec(),
            tail_type,
        );

        // Show the exploded dice alongside the original
        result.individual_rolls.extend(additional_rolls.iter());
    }

    result.total = total_result;
    result.kept_rolls = vec![total_result];
    result.notes.extend(explosion_notes);
}

// Cyberpunk Red damage (`cpd`): the dice total stays a plain sum, because the
// table subtracts the target's armor SP from it (and doubles it for an aimed
// head shot) before anything else happens.
//
// Two or more 6s inflict a Critical Injury. Its 5 bonus damage is deliberately
// NOT added to the total: RAW, that damage goes straight to Hit Points without
// ablating armor and without being modified by hit location, so it cannot ride
// along on a number that armor is about to reduce. The Critical Injury lands
// even when no damage at all got through the target's SP.
//
// The 6s are counted before any `*` multiplier is applied, which is what makes
// autofire (`cpd2 * 3`) come out right: RAW checks the raw 2d6 for double 6s
// and multiplies afterwards.
//
// The 2d6 table roll is made here, but the injury tables themselves are
// corebook content and are not reproduced -- the player looks up the number.
fn apply_cyberpunk_red_damage(
    result: &mut RollResult,
    rng: &mut impl Rng,
    sides: u32,
) -> Result<()> {
    if sides != 6 {
        return Err(anyhow!("Cyberpunk Red damage rolls d6s, like `cpd3`"));
    }

    let sixes = result
        .individual_rolls
        .iter()
        .filter(|&&roll| roll == 6)
        .count();

    if sixes < 2 {
        return Ok(());
    }

    let first_injury_die = rng.random_range(1..=6);
    let second_injury_die = rng.random_range(1..=6);
    let injury_total = first_injury_die + second_injury_die;

    result.notes.push(format!(
        "💥 **CRITICAL INJURY!** ({sixes} sixes): 5 bonus damage straight to HP, ignoring armor"
    ));
    result.notes.push(format!(
        "Critical Injury table: [{first_injury_die}, {second_injury_die}] = {injury_total} (Body, or Head on an aimed head shot)"
    ));

    Ok(())
}

fn apply_mathematical_modifiers_to_cpr_total(
    result: &mut RollResult,
    dice: &DiceRoll,
) -> Result<()> {
    // `+`/`-` are accumulated and applied last so a CPR damage multiplier such
    // as `cpd2 * 3` scales the dice total alone, not the flat bonus.
    let mut modifier_total = 0;

    for modifier in &dice.modifiers {
        match ArithmeticOp::from_modifier(modifier)? {
            Some(op @ (ArithmeticOp::Add(_) | ArithmeticOp::Subtract(_))) => {
                op.apply(&mut modifier_total)?
            }
            Some(op) => op.apply(&mut result.total)?,
            None => {} // Skip non-mathematical modifiers
        }
    }

    if modifier_total != 0 {
        ArithmeticOp::Add(modifier_total).apply(&mut result.total)?;
    }

    Ok(())
}

fn apply_witcher_mechanics(result: &mut RollResult, rng: &mut impl Rng) -> Result<()> {
    // Witcher only works with exactly 1d10
    if result.individual_rolls.len() != 1 {
        return Err(anyhow!("Witcher rolls one d10: write `wit`"));
    }

    let original_roll = result.individual_rolls[0];
    let mut total_result = original_roll;
    let mut additional_rolls = Vec::new();
    let mut explosion_notes = Vec::new();
    let mut explosion_count = 0;
    const MAX_EXPLOSIONS: usize = 100;

    // Handle indefinite explosions - key difference from Cyberpunk Red
    let mut current_roll = original_roll;

    loop {
        if explosion_count >= MAX_EXPLOSIONS {
            explosion_notes.push("Stopped after 100 explosions".to_string());
            break;
        }

        match current_roll {
            10 => {
                // Critical Success: Roll another d10 and add it
                let additional_roll = rng.random_range(1..=10);
                additional_rolls.push(additional_roll);
                total_result += additional_roll;
                explosion_count += 1;

                if explosion_count == 1 {
                    explosion_notes.push(format!(
                        "⚔️ **CRITICAL SUCCESS!** Rolled 10, added {additional_roll}"
                    ));
                } else {
                    explosion_notes.push(format!(
                        "🔥 **EXPLOSION CONTINUES!** Added {additional_roll}"
                    ));
                }

                current_roll = additional_roll;
                // Continue loop if we rolled another 10 (indefinite explosion)
                if current_roll != 10 {
                    break;
                }
            }
            1 => {
                // Critical Failure: Roll another d10 and subtract it
                let additional_roll = rng.random_range(1..=10);
                // Stored positive: the dice group carrying these rolls is already
                // typed "subtract", which renders the minus sign. Storing a negative
                // here printed "- [-3]" and, for a subtracted 1, collided with the
                // `-1` Marvel-logo sentinel in `format_dice_groups`.
                additional_rolls.push(additional_roll);
                total_result -= additional_roll;
                explosion_count += 1;

                if explosion_count == 1 {
                    explosion_notes.push(format!(
                        "💀 **CRITICAL FAILURE!** Rolled 1, subtracted {additional_roll}"
                    ));
                } else {
                    explosion_notes.push(format!(
                        "💥 **FAILURE CONTINUES!** Subtracted {additional_roll}"
                    ));
                }

                current_roll = additional_roll;
                // Continue loop if we rolled another 1 (indefinite explosion)
                if current_roll != 1 {
                    break;
                }
            }
            _ => {
                // Normal roll, no explosion
                break;
            }
        }
    }

    finalize_d10_explosion(
        result,
        original_roll,
        &additional_rolls,
        total_result,
        explosion_notes,
    );

    Ok(())
}

fn apply_cypher_system_mechanics(result: &mut RollResult, level: u32) -> Result<()> {
    if result.individual_rolls.is_empty() {
        return Err(anyhow!("No dice rolled for Cypher System"));
    }

    // Cypher System Reference Document: a bonus counts toward the target ("If
    // a character adds 1 to a d20 roll for some reason, it changes a target
    // number of 15 to 14"), so success compares the total. Special rolls read
    // the die itself. It judged the bare die, so `cs 3 + 2` showed a total of
    // 10 and FAILURE against 9.
    let natural = result.individual_rolls[0];
    let target_number = level * 3;
    let total = result.total;
    let success = total >= target_number as i32;

    // Clear any existing success/failure counts - Cypher is binary success/fail
    result.successes = None;
    result.failures = None;
    result.botches = None;

    let verdict = if success { "SUCCESS" } else { "FAILURE" };
    result.notes.push(format!(
        "**{verdict}** (rolled {total} vs target {target_number})"
    ));

    // A natural 19 or 20 is a minor or major effect only "and the roll is a
    // success"; a natural 17 or 18 adds 1 or 2 damage in combat, with "no
    // special effect options". They were all labelled minor effects.
    match natural {
        1 => result
            .notes
            .push("**GM INTRUSION** (Natural 1)".to_string()),
        17 | 18 => result.notes.push(format!(
            "Natural {natural}: +{} damage if this is an attack",
            natural - 16
        )),
        19 if success => result
            .notes
            .push("**MINOR EFFECT** (Natural 19)".to_string()),
        20 if success => result
            .notes
            .push("**MAJOR EFFECT** (Natural 20)".to_string()),
        _ => {}
    }

    result.notes.push(format!("Cypher level {level} task"));

    Ok(())
}

pub fn handle_brave_new_world_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let mut result = RollResult::from_dice(&dice);

    let pool_size = dice.count;

    // Verify we have the BNW modifier
    dice.modifiers
        .iter()
        .find(|m| matches!(m, Modifier::BraveNewWorld(_)))
        .ok_or_else(|| anyhow!("Expected Brave New World modifier"))?;

    // Roll the initial dice pool
    let mut all_results = Vec::new();
    for _ in 0..pool_size {
        all_results.push(rng.random_range(1..=6));
    }

    // Handle exploding 6s - each 6 creates a new result option
    let mut explosion_count = 0;
    let mut i = 0;
    while i < all_results.len() && explosion_count < 100 {
        if all_results[i] == 6 {
            let explosion = rng.random_range(1..=6);
            // BNW explosions create separate results, not additions
            all_results.push(all_results[i] + explosion);
            explosion_count += 1;
        }
        i += 1;
    }

    // Check for disaster (majority of 1s in original pool)
    let bnw_ones_count = all_results[..pool_size as usize]
        .iter()
        .filter(|&&roll| roll == 1)
        .count();
    let is_disaster = pool_size >= 4 && bnw_ones_count > (pool_size as usize / 2);

    // Take the highest result (BNW uses highest, not sum)
    let highest_result = *all_results.iter().max().unwrap_or(&1);

    // Store all rolls for display
    result.individual_rolls = all_results.clone();
    result.kept_rolls = vec![highest_result];

    // Set the total to the highest result
    result.total = highest_result;

    // Create dice group for display
    push_dice_group(
        &mut result,
        format!("{pool_size}d6 bnw"),
        all_results,
        "base",
    );

    // Add notes about the system and special results
    if is_disaster {
        result
            .notes
            .push("**Disaster!** More than half the dice rolled 1".to_string());
        result.total = 0; // Disasters always fail regardless of other dice
    }

    if explosion_count > 0 {
        result.notes.push(format!(
            "{explosion_count} {} exploded on 6s",
            noun(explosion_count, "die", "dice")
        ));
    }

    // A disaster's own note says why the result is 0; no die shows it
    if !is_disaster {
        result.notes.push(format!("Highest die: {highest_result}"));
    }

    // Apply any mathematical modifiers after the core BNW mechanics
    apply_modifier_expression(&mut result, &dice.modifiers, STANDARD_MATH_RULES, rng)?;

    Ok(result)
}

fn handle_conan_skill_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let mut result = RollResult::from_dice(&dice);

    // Find the ConanSkill modifier to get dice count
    let dice_count = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::ConanSkill(count) = m {
                Some(*count)
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("Expected ConanSkill modifier"))?;

    // 1. Roll the base skill dice (d20s)
    for _ in 0..dice_count {
        result.individual_rolls.push(rng.random_range(1..=20));
    }

    result.kept_rolls = result.individual_rolls.clone();
    let skill_dice_total: i32 = result.individual_rolls.iter().sum();
    result.total = skill_dice_total;

    // A Conan test is only meaningful against a Target Number, so the successes
    // are counted here and only here.
    let scored_test = find_two_d20_test(&dice.modifiers);
    if let Some((target, focus, complication)) = scored_test {
        apply_two_d20_test(&mut result, target, focus, complication)?;
    }

    // Create dice group for skill dice
    let rolls = result.individual_rolls.clone();
    push_dice_group(&mut result, format!("{dice_count}d20"), rolls, "base");

    // 2. Process AddDice modifiers (the combat dice: `conan3cd5` adds `5d6 cd5`)
    let mut combat_dice_total = 0;
    let mut has_combat_dice = false;
    let mut combat_specials = 0;

    for modifier in &dice.modifiers {
        if let Modifier::AddDice(additional_dice) = modifier {
            // Roll the additional dice
            let additional_result = roll_dice_with_rng(additional_dice.clone(), rng)?;

            // Check if these are d6 dice that should use Conan combat interpretation
            if additional_dice.sides == 6 {
                // Apply Conan combat dice interpretation to the d6 results
                let (combat_damage, effects) =
                    conan_combat_totals(&additional_result.individual_rolls);
                combat_dice_total += combat_damage;
                combat_specials += effects;
                has_combat_dice = true;

                // Add combat dice to display
                result
                    .individual_rolls
                    .extend(additional_result.individual_rolls.clone());
                result
                    .kept_rolls
                    .extend(additional_result.kept_rolls.clone());

                // With any dropped dice struck through, as on other rolls: only
                // the kept dice showed (`conan3cd5 + 2d6 k1` read `+ [5]`)
                add_dice_group(&mut result, additional_dice, &additional_result, "add");
            } else {
                // Regular additional dice (not combat)
                result.total = result
                    .total
                    .checked_add(additional_result.total)
                    .ok_or_else(result_too_large)?;
                result
                    .individual_rolls
                    .extend(additional_result.individual_rolls.clone());
                result
                    .kept_rolls
                    .extend(additional_result.kept_rolls.clone());

                add_dice_group(&mut result, additional_dice, &additional_result, "add");
            }
        }
    }

    // 3. Damage is deliberately kept out of the success count: successes come
    // from the d20s and damage from the d6s, and adding them together produces a
    // number that is neither. On an attack the damage *is* the total, so the
    // d20 faces come back out of it — they were only ever a success count.
    if has_combat_dice {
        result.total = result
            .total
            .checked_sub(skill_dice_total)
            .and_then(|total| total.checked_add(combat_dice_total))
            .ok_or_else(result_too_large)?;
    }

    // Without a Target Number this is the rulebook's basic skill test — "To make
    // a skill test, roll 2d20" — and nothing more: the player reads the faces
    // against their own Attribute and Expertise. A sum of d20s is not a quantity
    // Conan uses, so none is shown.
    //
    // Two things earn a total back. Combat dice make it the damage, which is
    // real. Arithmetic makes it whatever the player asked for, and silently
    // dropping a `+ 2` they typed would be worse than printing a number the
    // system has no use for.
    let plain_skill_test = scored_test.is_none()
        && !has_combat_dice
        && !dice.modifiers.iter().any(is_arithmetic_modifier);

    if plain_skill_test {
        result.no_results = true;
    }

    // 4. Apply regular mathematical modifiers (if any)
    apply_arithmetic_modifiers(&dice.modifiers, &mut result.total)?;

    // 5. Add notes for combat dice
    if has_combat_dice {
        // Damage only needs stating when a `tn#` has taken the total slot for
        // the success count; otherwise the total already is the damage. Effects
        // ride along in the same note rather than costing a second line.
        if result.successes.is_some() {
            result.notes.push(if combat_specials > 0 {
                let effects = noun(combat_specials, "effect", "effects");
                format!("{combat_dice_total} damage, {combat_specials} {effects}")
            } else {
                format!("{combat_dice_total} damage")
            });
        } else if combat_specials > 0 {
            let effects = noun(combat_specials, "special effect", "special effects");
            result.notes.push(format!("{combat_specials} {effects}"));
        }

        // Add the interpretation rule note
        result
            .notes
            .push("Combat dice: 1 = 1, 2 = 2, 3-4 = 0, 5-6 = 1 and an effect".to_string());
    }

    Ok(result)
}

/// Conan Combat Dice, as `(damage, effects)`: a 1 deals 1 damage, a 2 deals 2,
/// a 3 or 4 deals none, and a 5 or 6 deals 1 damage plus an Effect.
///
/// Both quantities come out of one pass so the damage and the Effect count can
/// never disagree about what a die showed.
fn conan_combat_totals(rolls: &[i32]) -> (i32, i32) {
    let mut damage = 0;
    let mut effects = 0;

    for &roll in rolls {
        match roll {
            1 => damage += 1,
            2 => damage += 2,
            3 | 4 => { /* no damage */ }
            5 | 6 => {
                damage += 1;
                effects += 1;
            }
            _ => {}
        }
    }

    (damage, effects)
}

fn handle_conan_combat_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let mut result = RollResult::from_dice(&dice);

    // Find the ConanCombat modifier to get dice count
    let dice_count = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::ConanCombat(count) = m {
                Some(*count)
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("Expected ConanCombat modifier"))?;

    // Roll the combat dice (d6s)
    for _ in 0..dice_count {
        result.individual_rolls.push(rng.random_range(1..=6));
    }

    // Combat dice deal damage; they are not a success count and must not be
    // reported as one.
    let (damage, specials) = conan_combat_totals(&result.individual_rolls);

    result.total = damage;
    result.kept_rolls = result.individual_rolls.clone();

    // Create dice group for display
    let rolls = result.individual_rolls.clone();
    push_dice_group(&mut result, format!("{dice_count}d6"), rolls, "base");

    // Apply mathematical modifiers to the final total
    apply_arithmetic_modifiers(&dice.modifiers, &mut result.total)?;

    if specials > 0 {
        let effects = noun(specials, "special effect", "special effects");
        result.notes.push(format!("{specials} {effects}"));
    }
    result
        .notes
        .push("Combat dice: 1 = 1, 2 = 2, 3-4 = 0, 5-6 = 1 and an effect".to_string());

    Ok(result)
}

fn handle_silhouette_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let dice_count = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::Silhouette(count) = m {
                Some(*count)
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("Expected Silhouette modifier"))?;

    // Initialize complete RollResult structure
    let mut result = RollResult::from_dice(&dice);

    // Roll the dice pool
    for _ in 0..dice_count {
        result.individual_rolls.push(rng.random_range(1..=6));
    }

    // Find highest die
    let highest_die = *result.individual_rolls.iter().max().unwrap_or(&1);

    // Count extra 6s and add to result
    let sixes_count = result.individual_rolls.iter().filter(|&&x| x == 6).count();
    let extra_sixes = if sixes_count > 0 { sixes_count - 1 } else { 0 };
    let silhouette_result = highest_die + extra_sixes as i32;

    // Set kept rolls and total
    result.kept_rolls = vec![silhouette_result];
    result.total = silhouette_result;

    // Create dice group for display
    let rolls = result.individual_rolls.clone();
    push_dice_group(
        &mut result,
        format!("{dice_count}d6 Silhouette"),
        rolls,
        "base",
    );

    // Add explanatory notes
    // The first 6 is the highest die; each 6 after it is the "extra" one.
    if extra_sixes > 0 {
        let extra = if extra_sixes == 1 { "6 adds" } else { "6s add" };
        result
            .notes
            .push(format!("{extra_sixes} extra {extra} +{extra_sixes}"));
    }

    // Apply mathematical modifiers to final result
    apply_modifier_expression(&mut result, &dice.modifiers, STANDARD_MATH_RULES, rng)?;

    Ok(result)
}

fn keep_middle_dice(result: &mut RollResult, count: usize) -> Result<()> {
    let available_dice = result.individual_rolls.len();

    // If we want to keep all or more dice than available, keep all
    if count >= available_dice {
        return Ok(());
    }

    // Create indexed rolls for tracking original positions
    let mut indexed_rolls = indexed_rolls(result);

    // Sort by value to identify middle dice
    indexed_rolls.sort_by_key(|&(_, roll)| roll);

    // Calculate how many dice to drop from each end
    let total_to_drop = available_dice - count;
    let drop_from_low = total_to_drop / 2;
    let drop_from_high = total_to_drop - drop_from_low;

    // Determine which dice to keep (middle indices after sorting)
    let keep_start = drop_from_low;
    let keep_end = available_dice - drop_from_high;

    let kept_indices: Vec<usize> = indexed_rolls[keep_start..keep_end]
        .iter()
        .map(|&(i, _)| i)
        .collect();

    partition_kept_dice(result, &kept_indices);
    Ok(())
}

fn find_target_modifier_positions(modifiers: &[Modifier]) -> Vec<usize> {
    modifiers
        .iter()
        .enumerate()
        .filter(|(_, m)| m.is_target())
        .map(|(i, _)| i)
        .collect()
}

fn apply_pre_target_mathematical_modifiers(
    result: &mut RollResult,
    modifiers: &[Modifier],
) -> Result<()> {
    // Apply each mathematical modifier to individual dice, including the
    // dice groups used for display. Dropped dice get it too, though they are
    // never counted: the display lists every die and then strikes the dropped
    // ones, and `4d6 k2 + 1 t5` struck them unmodified, so they matched nothing.
    for modifier in modifiers {
        let Some(op) = ArithmeticOp::from_modifier(modifier)? else {
            continue;
        };
        // Not the imploded dice: they come off the total as rolled
        let group_rolls = result
            .dice_groups
            .iter_mut()
            .filter(|g| g._description != "imploded dice")
            .flat_map(|g| g.rolls.iter_mut());
        for die_value in result
            .kept_rolls
            .iter_mut()
            .chain(result.individual_rolls.iter_mut())
            .chain(result.dropped_rolls.iter_mut())
            .chain(group_rolls)
        {
            op.apply(die_value)?;
        }
    }

    // Update the total to reflect the modified dice values. Imploded dice
    // still come off it: rebuilt from the kept dice alone, `4d1 i1 + 1 b1`
    // showed 8 where its dice add up to 4.
    result.total = checked_sum(&result.kept_rolls)?
        .checked_sub(checked_sum(&result.implosion_rolls)?)
        .ok_or_else(result_too_large)?;

    Ok(())
}

fn apply_cancel_modifier(result: &mut RollResult) -> Result<()> {
    // Cancel modifier only works if we have failures tracked
    if result.failures.is_none() {
        result
            .notes
            .push("Cancel modifier requires failure counting (f#) to work".to_string());
        return Ok(());
    }

    // Count 10s and 1s across the whole pool. Added dice that counted their own
    // target are in it too: left out, `4wod8c + 1d10 t8` let a 1 on the added
    // die stand against a 10 that `5wod8c` would have cancelled it with.
    let pool = || {
        result
            .kept_rolls
            .iter()
            .chain(&result.self_counted_operand_rolls)
    };
    let tens_count = pool().filter(|&&roll| roll == 10).count() as i32;
    let ones_count = pool().filter(|&&roll| roll == 1).count() as i32;

    let current_failures = result.failures.unwrap_or(0);

    // Cancel 1s with 10s on a 1:1 basis
    let cancellations = std::cmp::min(tens_count, ones_count);

    // Only add notes when cancellations actually occur
    if cancellations > 0 {
        // Reduce failures by the number of cancellations
        let new_failures = current_failures - cancellations;
        result.failures = Some(std::cmp::max(0, new_failures));

        let failures = noun(cancellations, "failure", "failures");
        let successes = noun(cancellations, "success", "successes");
        result.notes.push(format!(
            "**CANCELLED**: {cancellations} {failures} (1s) cancelled by {cancellations} {successes} (10s)",
        ));
    }

    Ok(())
}

fn count_dice_with_double_success(
    result: &mut RollResult,
    target: u32,
    double_success_value: u32,
) -> Result<()> {
    let success_count = result
        .kept_rolls
        .iter()
        .map(|&roll| {
            if roll >= double_success_value as i32 {
                2 // Double success
            } else if roll >= target as i32 {
                1 // Single success
            } else {
                0 // No success
            }
        })
        .sum::<i32>();

    // Add to existing success count (preserves existing multi-target behavior)
    result.successes = Some(result.successes.unwrap_or(0) + success_count);

    // Add explanatory note
    if double_success_value == target {
        result
            .notes
            .push(format!("{double_success_value}+ is 2 successes"));
    } else {
        result.notes.push(format!(
            "{target}+ is 1 success, {double_success_value}+ is 2"
        ));
    }

    Ok(())
}

fn count_dice_with_target_lower_double_success(
    result: &mut RollResult,
    target: u32,
    double_success_value: u32,
) -> Result<()> {
    let success_count = result
        .kept_rolls
        .iter()
        .map(|&roll| {
            if roll <= double_success_value as i32 {
                2 // Double success (roll is ≤ double_success_value)
            } else if roll <= target as i32 {
                1 // Single success (roll is ≤ target but > double_success_value)
            } else {
                0 // No success (roll is > target)
            }
        })
        .sum::<i32>();

    // Add to existing success count
    result.successes = Some(result.successes.unwrap_or(0) + success_count);

    // Add explanatory note
    if double_success_value == target {
        result
            .notes
            .push(format!("{double_success_value} or less is 2 successes"));
    } else {
        result.notes.push(format!(
            "{double_success_value} or less is 2 successes, {target} or less is 1"
        ));
    }

    Ok(())
}

/// The `tn#` parameters of a roll, if it carries one.
fn find_two_d20_test(modifiers: &[Modifier]) -> Option<(u32, u32, u32)> {
    modifiers.iter().find_map(|modifier| match modifier {
        Modifier::TwoD20Test {
            target,
            focus,
            complication,
        } => Some((*target, *focus, *complication)),
        _ => None,
    })
}

/// Count a Conan / 2d20 skill test over the kept dice.
///
/// Successes and Complications are counted independently rather than as
/// branches of one decision: a 20 causes a Complication *and* can still be a
/// success, because a Complication never turns a passed test into a failed one.
///
/// A Focus of 0 means the roll has no critical range at all, which is the
/// correct reading for Conan — a natural 1 carries no special rule and only
/// doubles by being at or under the Focus. The parser guarantees
/// `focus <= target`, so any die that doubles is necessarily also a success.
///
/// The Focus is counted as a second pass over the same dice rather than as a
/// doubling rule, which is what the rulebook describes: a die at or under the
/// Focus "generates one additional success" on top of the one it already
/// scored. It also keeps the output to a single line — the player chose these
/// numbers, so restating them back at them is noise.
fn apply_two_d20_test(
    result: &mut RollResult,
    target: u32,
    focus: u32,
    complication: u32,
) -> Result<()> {
    count_dice_matching(result, |roll| roll <= target as i32, "successes")?;
    if focus > 0 {
        count_dice_matching(result, |roll| roll <= focus as i32, "successes")?;
    }

    let complications = result
        .kept_rolls
        .iter()
        .filter(|&&roll| roll >= complication as i32)
        .count();

    if complications > 0 {
        let plural = if complications == 1 { "" } else { "s" };
        result
            .notes
            .push(format!("{complications} complication{plural}"));
    }

    Ok(())
}

fn handle_vtm5_roll(
    dice: DiceRoll,
    rng: &mut impl Rng,
    pool_size: u32,
    hunger_dice: u32,
) -> Result<RollResult> {
    // Initialize result structure
    let mut result = RollResult {
        successes: Some(0),
        ..RollResult::from_dice(&dice)
    };

    let regular_dice = pool_size - hunger_dice;
    let mut regular_rolls = Vec::new();
    let mut hunger_rolls = Vec::new();

    // Roll regular dice
    for _ in 0..regular_dice {
        regular_rolls.push(rng.random_range(1..=10));
    }

    // Roll hunger dice
    for _ in 0..hunger_dice {
        hunger_rolls.push(rng.random_range(1..=10));
    }

    // Combine all rolls for display
    result.individual_rolls.extend(&regular_rolls);
    result.individual_rolls.extend(&hunger_rolls);
    result.kept_rolls = result.individual_rolls.clone();

    // Create dice groups for display
    if !regular_rolls.is_empty() {
        push_dice_group(
            &mut result,
            format!("{regular_dice}d10 Regular"),
            regular_rolls.clone(),
            "regular",
        );
    }

    if !hunger_rolls.is_empty() {
        push_dice_group(
            &mut result,
            format!("{hunger_dice}d10 Hunger"),
            hunger_rolls.clone(),
            "hunger",
        );
    }

    // Calculate basic successes (6+)
    let regular_successes = regular_rolls.iter().filter(|&&r| r >= 6).count();
    let hunger_successes = hunger_rolls.iter().filter(|&&r| r >= 6).count();
    let mut total_successes = regular_successes + hunger_successes;

    // Count 10s for critical success calculation
    let regular_tens = regular_rolls.iter().filter(|&&r| r == 10).count();
    let hunger_tens = hunger_rolls.iter().filter(|&&r| r == 10).count();
    let total_tens = regular_tens + hunger_tens;

    // Apply critical success rule: pairs of 10s = 4 successes each pair
    if total_tens >= 2 {
        let pairs = total_tens / 2;
        let extra_successes = pairs * 2; // Each pair adds 2 extra (4 total - 2 base = 2 extra)
        total_successes += extra_successes;
        result.notes.push(format!(
            "{pairs} {} of 10s {} +{extra_successes} successes",
            noun(pairs, "pair", "pairs"),
            noun(pairs, "adds", "add")
        ));
    }

    // Check for special results
    let has_successes = total_successes > 0;
    let has_crit = total_tens >= 2;
    let has_hunger_tens = hunger_tens > 0;
    let has_hunger_ones = hunger_rolls.contains(&1);

    // Determine result type and add notes
    if has_crit && has_successes && has_hunger_tens {
        result
            .notes
            .push("**MESSY CRITICAL**: a Hunger die rolled 10".to_string());
    } else if has_crit && has_successes {
        result.notes.push("**CRITICAL SUCCESS**".to_string());
    } else if !has_successes && has_hunger_ones {
        result
            .notes
            .push("**BESTIAL FAILURE**: a Hunger die rolled 1".to_string());
    } else if !has_successes {
        result.notes.push("**FAILURE**".to_string());
    }

    result.successes = Some(total_successes as i32);
    result.total = total_successes as i32;

    // Apply any mathematical modifiers to the success count
    apply_mathematical_modifiers_to_vtm5_successes(&mut result, &dice)?;

    Ok(result)
}

// Helper function to apply mathematical modifiers to VTM5 success counts
fn apply_mathematical_modifiers_to_vtm5_successes(
    result: &mut RollResult,
    dice: &DiceRoll,
) -> Result<()> {
    for modifier in &dice.modifiers {
        // A VTM5 roll is read in successes, so the total tracks them; both move
        // together, and only when there is a success count to move.
        if let Some(op) = ArithmeticOp::from_modifier(modifier)?
            && let Some(mut successes) = result.successes
        {
            op.apply(&mut successes)?;
            result.successes = Some(successes);
            op.apply(&mut result.total)?;
        }
    }
    Ok(())
}

fn apply_laser_feelings_mechanics(
    result: &mut RollResult,
    target: u32,
    roll_type: &LaserFeelingsType,
) -> Result<()> {
    if result.individual_rolls.is_empty() {
        return Err(anyhow!("No dice rolled for Lasers & Feelings"));
    }

    // Validate that we're using d6s
    let all_d6 = result
        .individual_rolls
        .iter()
        .all(|&roll| (1..=6).contains(&roll));
    if !all_d6 {
        return Err(anyhow!("Lasers & Feelings rolls d6s, like `2lf4`"));
    }

    let target_i32 = target as i32;
    let mut successes = 0;
    let mut laser_feelings_count = 0;

    // Count successes and LASER FEELINGS
    for &roll in &result.individual_rolls {
        match roll_type {
            LaserFeelingsType::Lasers => {
                // Lasers: success on <= target
                if roll <= target_i32 {
                    successes += 1;
                }
            }
            LaserFeelingsType::Feelings => {
                // Feelings: success on >= target
                if roll >= target_i32 {
                    successes += 1;
                }
            }
        }

        // LASER FEELINGS: rolling exactly the target number
        if roll == target_i32 {
            laser_feelings_count += 1;
        }
    }

    // Set success count
    result.successes = Some(successes);

    // Clear any existing total since this is a success-counting system
    result.total = 0;

    // The dice rolled, not the alias's pool: `2lf4 + 1d6` (the bot's own
    // advice for a bonus) rolls 3d6, and the note said "2d6". Dropped dice
    // were rolled too (`3lf3f k2` rolls 3d6).
    let dice_count = result.individual_rolls.len() + result.dropped_rolls.len();
    result
        .notes
        .push(format!("{roll_type}, number {target}, {dice_count}d6"));

    if laser_feelings_count > 0 {
        result.notes.push(format!(
            "💡 **{laser_feelings_count}** LASER FEELINGS! Ask the GM a question!"
        ));
    }

    Ok(())
}

fn apply_alien_base_modifier(result: &mut RollResult) -> Result<()> {
    // Count 6s as successes for base Alien dice
    let success_count = result.kept_rolls.iter().filter(|&&roll| roll == 6).count() as i32;

    result.successes = Some(result.successes.unwrap_or(0) + success_count);

    Ok(())
}

/// The push offer as the stress dice write it. Merged into the whole roll it
/// names the push alias, which the stress dice alone can't know
/// (`merge_operand_notes`): "add `p`" read as `alien4s2 + 1d6p` or a comment.
const ALIEN_PUSH_NOTE: &str = "🔄 You can push this roll";

/// `pushed` is set on the roll the push alias made: it was already pushed, so
/// neither push note (offering one, or saying the 1s forbid one) applies.
fn apply_alien_stress_modifier(
    result: &mut RollResult,
    stress_level: u32,
    pushed: bool,
    rng: &mut impl Rng,
) -> Result<()> {
    // Count 6s as successes for stress dice
    let success_count = result.kept_rolls.iter().filter(|&&roll| roll == 6).count() as i32;

    result.successes = Some(result.successes.unwrap_or(0) + success_count);

    // Count 1s on stress dice for panic checks
    let ones_count = result.kept_rolls.iter().filter(|&&roll| roll == 1).count() as i32;

    result.alien_stress_ones = Some(ones_count);
    result.alien_stress_level = Some(stress_level);

    // If we rolled any 1s on stress dice, trigger panic roll
    if ones_count > 0 {
        let panic_roll = rng.random_range(1..=6) + stress_level as i32;
        result.alien_panic_roll = Some(panic_roll);

        // Add panic roll note with interpretation. One Panic Roll is made no
        // matter how many stress dice came up 1, so this is always 1d6.
        let panic_effect = interpret_panic_roll(panic_roll);
        result.notes.push(format!(
            "💀 **PANIC ROLL**: 1d6 + {stress_level} stress = **{panic_roll}** → {panic_effect}"
        ));

        // Add flavor note about push restriction
        if !pushed {
            result
                .notes
                .push("⚠️ **Can't push this roll**: a stress die rolled 1".to_string());
        }
    } else if !pushed && stress_level < ALIEN_MAX_STRESS {
        // At the cap a push is refused (aliases::alien_push_refusal), so the
        // note offered a push that would then fail
        result.notes.push(ALIEN_PUSH_NOTE.to_string());
    }

    Ok(())
}

/// The ALIEN RPG Panic Table, keyed by 1d6 + Stress Level.
///
/// The table runs from "Keeping it together" at 6 or less up to Catatonic at
/// 15 or more; there is no result above Catatonic. Keep this in step with the
/// core rulebook — every entry from 7 up shifts if a row is added or dropped.
fn interpret_panic_roll(panic_total: i32) -> String {
    match panic_total {
        ..=6 => "Keeping it together".to_string(),
        7 => "Nervous Twitch - Stress +1 for you and friendly PCs at SHORT range".to_string(),
        8 => "Tremble - AGILITY rolls suffer -2 until your panic stops".to_string(),
        9 => "Drop Item - You drop a weapon or important item, Stress +1".to_string(),
        10 => {
            "Freeze - You lose your next slow action, Stress +1 for you and nearby friends"
                .to_string()
        }
        11 => "Seek Cover - You must use your next action to move to safety".to_string(),
        12 => "Scream - You lose your next slow action, Stress -1, and everyone who hears you must make a Panic Roll".to_string(),
        13 => "Flee - You must flee to a safe place and refuse to leave it, Stress -1, and everyone who sees you must make a Panic Roll".to_string(),
        14 => "Berserk - You attack the nearest person or creature, and every witness must make a Panic Roll".to_string(),
        _ => "Catatonic - You collapse and cannot talk or move".to_string(),
    }
}

/// Apply Forged in the Dark standard mechanics
/// - Take the highest die from the pool
/// - Classify result: 1-3=failure, 4-5=partial success, 6=success, multiple 6s=critical
fn apply_forged_dark_mechanics(result: &mut RollResult) -> Result<()> {
    // Find the highest die
    let Some(&highest_die) = result.kept_rolls.iter().max() else {
        return Err(anyhow!("No dice to apply FitD mechanics to"));
    };

    // Count how many 6s we have for critical success detection
    let six_count = result.kept_rolls.iter().filter(|&&die| die == 6).count();

    // Classify the result based on highest die
    let (outcome, fitd_result) = match highest_die {
        1..=3 => ("FAILURE", "Bad outcome - GM makes a move"),
        4..=5 => ("PARTIAL SUCCESS", "You do it, but with consequences"),
        6 => {
            if six_count > 1 {
                ("CRITICAL SUCCESS", "Great effect + extra advantage!")
            } else {
                ("SUCCESS", "You do it well")
            }
        }
        _ => ("UNKNOWN", "Invalid die result"), // Shouldn't happen with d6s
    };

    // Store the result
    result.fitd_outcome = Some(outcome.to_string());
    result.fitd_result = Some(fitd_result.to_string());
    result.fitd_highest_die = Some(highest_die);

    if six_count > 1 {
        result
            .notes
            .push(format!("⚡ {six_count} sixes make it a critical"));
    }

    Ok(())
}

/// Apply Forged in the Dark zero dice mechanics
/// - Roll 2d6 and take the LOWEST result; it can never be a critical
/// - Same classification as standard FitD
fn apply_forged_dark_zero_mechanics(result: &mut RollResult) -> Result<()> {
    if result.kept_rolls.len() != 2 {
        return Err(anyhow!(
            "A zero-dice Forged in the Dark roll is written `fitd0`"
        ));
    }

    // Find the lowest die (opposite of standard FitD)
    let Some(&lowest_die) = result.kept_rolls.iter().min() else {
        return Err(anyhow!(
            "A zero-dice Forged in the Dark roll is written `fitd0`"
        ));
    };

    // Classify the result based on lowest die
    let (outcome, fitd_result) = match lowest_die {
        1..=3 => ("FAILURE", "Bad outcome - GM makes a hard move"),
        4..=5 => (
            "PARTIAL SUCCESS",
            "You do it, but with serious consequences",
        ),
        6 => ("SUCCESS", "You do it, but it's costly"),
        _ => ("UNKNOWN", "Invalid die result"),
    };

    // Store the result
    result.fitd_outcome = Some(outcome.to_string());
    result.fitd_result = Some(fitd_result.to_string());
    result.fitd_highest_die = Some(lowest_die); // Store as "highest" even though it's lowest

    result
        .notes
        .push("Zero dice: rolled 2d6 and kept the lower".to_string());

    Ok(())
}

fn finalize_success_failure_calculation(result: &mut RollResult) -> Result<()> {
    // Only apply failure subtraction if we have both successes and failures tracked
    if let (Some(successes), Some(failures)) = (result.successes, result.failures) {
        // Apply failure subtraction after all modifiers (including cancel) are processed
        let final_successes = successes - failures;
        result.successes = Some(final_successes);
    }
    Ok(())
}
/// Apply Daggerheart mechanics to a 2d12 roll (Hope and Fear dice)
///
/// Rules:
/// - Roll two d12 dice (Hope and Fear)
/// - Report individual values with labels
/// - If Hope > Fear: show "roll is TOTAL with Hope"
/// - If Fear > Hope: show "roll is TOTAL with Fear"
/// - If Hope == Fear: show "Critical Success!"
fn apply_daggerheart_mechanics(result: &mut RollResult) -> Result<()> {
    if result.dice_groups.is_empty() || result.dice_groups[0].rolls.is_empty() {
        return Err(anyhow!("No dice to apply Daggerheart mechanics to"));
    }

    let dice_group = &result.dice_groups[0];
    if dice_group.rolls.len() != 2 {
        return Err(anyhow!(
            "Daggerheart rolls its own Hope and Fear dice: write `dheart`"
        ));
    }

    let hope_die = dice_group.rolls[0];
    let fear_die = dice_group.rolls[1];

    // Hope vs Fear reads the bare d12s; the total keeps its math modifiers
    let total = result.total;

    // Determine the result based on Hope vs Fear
    let daggerheart_result = if hope_die == fear_die {
        "Critical Success!".to_string()
    } else if hope_die > fear_die {
        format!("{total} with Hope")
    } else {
        format!("{total} with Fear")
    };

    // The verdict goes in a note, never the comment: written there it replaced
    // the user's `! text`, and in a roll set Set 1's verdict became the Reason
    // shown for the whole set. Notes print under each set.
    result.notes.push(format!(
        "Hope {hope_die}, Fear {fear_die}: {daggerheart_result}"
    ));

    Ok(())
}

/// Apply Wild Words RPG mechanics (The Wildsea RPG system)
fn apply_wild_words_mechanics(
    result: &mut RollResult,
    cut_count: Option<u32>,
    sides: u32,
) -> Result<()> {
    if sides != 6 {
        return Err(anyhow!("Wild Words rolls d6s, like `ww4`"));
    }
    if result.individual_rolls.is_empty() {
        return Err(anyhow!("No dice to apply Wild Words mechanics to"));
    }

    // Start with all rolled dice
    let mut working_dice = result.individual_rolls.clone();

    // Apply cutting if specified (remove highest dice before evaluation)
    if let Some(cut) = cut_count {
        let cut_amount = cut as usize;
        if cut_amount >= working_dice.len() {
            return Err(anyhow!(
                "Can't cut {cut} {} from {} rolled; cut fewer, like `ww4c1`",
                noun(cut, "die", "dice"),
                working_dice.len()
            ));
        }

        // Sort dice in descending order and remove the highest ones
        working_dice.sort_by(|a, b| b.cmp(a)); // Sort descending
        let cut_dice: Vec<i32> = working_dice.drain(0..cut_amount).collect();

        // The cut dice show struck through after the group they came from, like
        // a keep or drop (`[6, 5, 5, 5] ~~[6, 5]~~`): listed with the rest, only
        // the note said which were cut. A cut can take an added die
        // (`ww4c2 + 1d6`), so each goes to the first group with an unstruck copy.
        for die in cut_dice {
            let group = result.dice_groups.iter_mut().find(|group| {
                let rolled = group.rolls.iter().filter(|&&r| r == die).count();
                let struck = group.dropped_rolls.iter().filter(|&&r| r == die).count();
                rolled > struck
            });
            if let Some(group) = group {
                group.dropped_rolls.push(die);
            }
        }

        let dice = noun(cut, "die", "dice");
        result.notes.push(format!("Cut {cut} highest {dice}"));
    }

    // Find the highest die value (this determines the result in Wild Words)
    let Some(&highest_die) = working_dice.iter().max() else {
        return Err(anyhow!("No dice remaining after cutting"));
    };

    // Check for doubles/triples (any matching values = twist)
    let has_twist = has_matching_dice(&working_dice);

    // Interpret the result based on highest die (Wild Words rules)
    let interpretation = match highest_die {
        6 => "Triumph",      // Complete success
        4 | 5 => "Conflict", // Success with drawback
        1..=3 => "Disaster", // Failure with complication
        _ => {
            return Err(anyhow!(
                "Wild Words dice must show 1-6, got {}",
                highest_die
            ));
        }
    };

    // Set the result total to the highest die (Wild Words uses highest die, not sum)
    result.total = highest_die;

    // Add interpretation note with twist indication
    let mut result_text = format!("{interpretation} ({highest_die})");
    if has_twist {
        result_text.push_str(", with a twist from the doubles");
    }
    result.notes.push(result_text);

    // Store the working dice for display (after cuts)
    result.kept_rolls = working_dice;

    Ok(())
}

fn apply_plot_die_conversion(result: &mut RollResult) -> Result<()> {
    let mut symbols = Vec::new();
    let mut plot_total = 0;

    for &roll in &result.kept_rolls {
        let (symbol, value) = match roll {
            1 => ("C+2", 2),
            2 => ("C+4", 4),
            3 | 4 => ("_", 0),
            5 | 6 => ("Opp", 0),
            _ => return Err(anyhow!("Invalid Plot die value: {}", roll)),
        };
        symbols.push(symbol.to_string());
        plot_total += value;
    }

    result.plot_symbols = Some(symbols);

    let original_dice_total: i32 = result.kept_rolls.iter().sum();
    let plot_adjustment = plot_total - original_dice_total;
    result.total = result
        .total
        .checked_add(plot_adjustment)
        .ok_or_else(result_too_large)?;

    Ok(())
}

/// The Darkest House (Monte Cook Games) House Die.
///
/// Every action roll — never a damage roll — is accompanied by an extra d6.
/// The House Die does not affect success or failure; if it is higher than
/// either die used for the action — that is, if it is the highest die on the
/// table — the house acts.  With a Boon or a Bane only the two dice actually
/// used count, so the discarded die is ignored here.
///
/// "Calling upon the house" (`tdhc`) adds the House Die to the result instead:
/// the house then acts automatically and the character gains a Doom.
fn apply_darkest_house_die(
    result: &mut RollResult,
    rng: &mut impl Rng,
    called_upon: bool,
) -> Result<()> {
    let action_dice = if result.kept_rolls.is_empty() {
        &result.individual_rolls
    } else {
        &result.kept_rolls
    };

    let highest_action_die = *action_dice
        .iter()
        .max()
        .ok_or_else(|| anyhow!("No dice rolled for The Darkest House"))?;

    let house_die = rng.random_range(1..=6);

    if called_upon {
        result.total = result
            .total
            .checked_add(house_die)
            .ok_or_else(result_too_large)?;
        result.notes.push(format!(
            "House Die: [{house_die}] added to the roll - 🏚️ The House acts, and you gain 1 Doom"
        ));
        return Ok(());
    }

    if house_die > highest_action_die {
        result
            .notes
            .push(format!("House Die: [{house_die}] - 🏚️ The House acts"));
    } else {
        result
            .notes
            .push(format!("House Die: [{house_die}] - The House waits"));
    }

    Ok(())
}

/// Helper function to detect matching dice values (for twist detection)
fn has_matching_dice(dice: &[i32]) -> bool {
    for i in 1..=6 {
        let count = dice.iter().filter(|&&x| x == i).count();
        if count >= 2 {
            return true; // Found doubles (or triples, etc.)
        }
    }
    false
}

pub fn handle_mutants_masterminds_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    // Initialize complete RollResult with all required fields
    let mut result = RollResult::from_dice(&dice);

    // Roll the dice
    for _ in 0..dice.count {
        let roll = rng.random_range(1..=dice.sides as i32);
        result.individual_rolls.push(roll);
        result.kept_rolls.push(roll);
    }

    // Create dice group for display
    let rolls = result.individual_rolls.clone();
    push_dice_group(
        &mut result,
        format!("{}d{}", dice.count, dice.sides),
        rolls,
        "base",
    );

    // Calculate base total
    result.total = checked_sum(&result.kept_rolls)?;

    // Apply mathematical modifiers (add, subtract, multiply, divide)
    apply_modifier_expression(&mut result, &dice.modifiers, STANDARD_MATH_RULES, rng)?;

    // Calculate degrees of success/failure against DC 10
    let dc = 10;
    let total_vs_dc = result.total.checked_sub(dc).ok_or_else(result_too_large)?;

    if total_vs_dc >= 0 {
        // Success: every 5 points above DC is one degree of success
        let degrees = (total_vs_dc / 5) + 1;
        result.successes = Some(degrees);

        if degrees == 1 {
            result.notes.push(format!(
                "**SUCCESS** (1 degree: rolled {} vs DC {})",
                result.total, dc
            ));
        } else {
            result.notes.push(format!(
                "**SUCCESS** ({} degrees: rolled {} vs DC {})",
                degrees, result.total, dc
            ));
        }
    } else {
        // Failure: the printed table anchors its failure bands at DC-5, not DC-1,
        // so missing by 1-5 is one degree, 6-10 is two, 11-15 is three. Both
        // sides use 5-wide bands; only the offset differs from the success case.
        // `-(x + 1)`, not `-x - 1`: the same number, but it cannot overflow
        // when `total_vs_dc` is i32::MIN.
        let degrees = (-(total_vs_dc + 1) / 5) + 1;
        result.failures = Some(degrees);

        if degrees == 1 {
            result.notes.push(format!(
                "**FAILURE** (1 degree: rolled {} vs DC {})",
                result.total, dc
            ));
        } else {
            result.notes.push(format!(
                "**FAILURE** ({} degrees: rolled {} vs DC {})",
                degrees, result.total, dc
            ));
        }
    }

    Ok(result)
}

// Warhammer Fantasy Roleplay 4e (`wfrp#`): roll-under d100 reporting Success
// Levels rather than a die total.
//
// SL is the tens digit of the target minus the tens digit of the roll, so the
// roll total carries the SL and the note carries the verdict. The note has to,
// because WFRP distinguishes +0 (scraped a success) from -0 (just missed) and
// an integer cannot.
//
// Two RAW rules ride on top of the subtraction:
//   - 01-05 always succeeds and 96-00 always fails, whatever the target. The SL
//     is then floored at +1 or capped at -1, "whichever is higher/lower", so an
//     automatic result never reports a better SL than it earned.
//   - Any double (11, 22 ... 99, 00) makes a success Astounding and a failure
//     Astounding in the other direction - a Critical Hit or Fumble in combat.
//     This is independent of SL and applies to the same roll.
//
// The die is rolled 1-100 with 100 standing in for 00, which is what puts
// 96-00 in the automatic failure band and gives 00 a tens digit of 10.
/// The reading of a single WFRP test, separated from the rolling so every
/// target/roll pair can be checked directly.
pub struct WfrpTest {
    pub success: bool,
    pub success_levels: i32,
    /// A double (11, 22 ... 99, 00): Astounding Success or Failure, and a
    /// Critical Hit or Fumble in combat.
    pub is_double: bool,
    /// Inside the 01-05 or 96-00 band, where the roll decides on its own.
    pub is_automatic: bool,
}

impl WfrpTest {
    /// Success Levels as WFRP writes them, including the "-0" of a test that
    /// failed on the ones digit alone.
    pub fn signed_success_levels(&self) -> String {
        if self.success_levels > 0 {
            format!("+{}", self.success_levels)
        } else if self.success_levels == 0 {
            // WFRP writes both, and they mean different things: +0 scraped a
            // success, -0 missed by the ones digit alone.
            if self.success { "+0" } else { "-0" }.to_string()
        } else {
            self.success_levels.to_string()
        }
    }

    fn notes(&self, target: i32) -> Vec<String> {
        let verdict = match (self.success, self.is_automatic) {
            (true, true) => "**AUTOMATIC SUCCESS** (01-05)",
            (true, false) => "**SUCCESS**",
            (false, true) => "**AUTOMATIC FAILURE** (96-00)",
            (false, false) => "**FAILURE**",
        };

        let mut notes = vec![format!(
            "{verdict}, {} SL (target {target})",
            self.signed_success_levels()
        )];

        if self.is_double {
            notes.push(
                if self.success {
                    "**ASTOUNDING SUCCESS** (doubles) - Critical Hit in combat"
                } else {
                    "**ASTOUNDING FAILURE** (doubles) - Fumble in combat"
                }
                .to_string(),
            );
        }

        notes
    }
}

/// Read a d100 against a WFRP target. `roll` is 1-100, with 100 standing in
/// for 00 - which is what places 96-00 in the automatic failure band and gives
/// 00 a tens digit of 10.
pub fn wfrp_test_outcome(target: i32, roll: i32) -> WfrpTest {
    let automatic_success = roll <= 5;
    let automatic_failure = roll >= 96;

    let success = if automatic_success {
        true
    } else if automatic_failure {
        false
    } else {
        roll <= target
    };

    // Success Levels are the tens digit of the target minus the tens digit of
    // the roll. An automatic result is then floored at +1 or capped at -1,
    // "whichever is higher/lower", so it never reports a better SL than earned.
    let rolled_success_levels = target / 10 - roll / 10;
    let success_levels = if automatic_success {
        rolled_success_levels.max(1)
    } else if automatic_failure {
        rolled_success_levels.min(-1)
    } else {
        rolled_success_levels
    };

    WfrpTest {
        success,
        success_levels,
        is_double: roll == 100 || roll / 10 == roll % 10,
        is_automatic: automatic_success || automatic_failure,
    }
}

fn handle_wfrp_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    let target = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::Wfrp(target) = m {
                Some(*target)
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("Expected WFRP modifier"))? as i32;

    let roll = rng.random_range(1..=100);
    let outcome = wfrp_test_outcome(target, roll);
    let notes = outcome.notes(target);

    // `successes` is left at its default of `None` so the value slot prints the
    // SL. `successes` would print "N successes", which is a different quantity
    // from a Success Level.
    Ok(RollResult {
        individual_rolls: vec![roll],
        kept_rolls: vec![roll],
        // The total is the SL, not the die: a WFRP test is read in Success
        // Levels, and the die itself is already shown in the roll display.
        total: outcome.success_levels,
        notes,
        ..RollResult::from_dice(&dice)
    })
}

/// The result of reading one Broken Empires d100 skill test.
pub struct BrokenEmpiresTest {
    pub success: bool,
    pub critical: bool,
    pub success_levels: i32,
    /// SL added for an effective skill over 100; included in `success_levels`.
    pub skill_bonus: i32,
    /// Expertise, not the roll, set `success_levels`.
    pub expertise_floor: bool,
}

impl BrokenEmpiresTest {
    fn notes(
        &self,
        skill: u32,
        modifier: i64,
        favor: u32,
        expertise: u32,
        roll: i32,
    ) -> Vec<String> {
        let verdict = match (self.success, self.critical, roll) {
            (true, true, _) => "**CRITICAL SUCCESS**",
            (true, false, 1..=5) => "**AUTOMATIC SUCCESS** (01-05)",
            (true, false, _) => "**SUCCESS**",
            (false, true, _) => "**CRITICAL FAILURE**",
            (false, false, 99..=100) => "**AUTOMATIC FAILURE** (99-00)",
            (false, false, _) => "**FAILURE**",
        };

        let favor_bonus = i64::from(favor) * 10;
        let effective_skill = i64::from(skill) + modifier + favor_bonus;
        // `skill 60 - 20 + 20 Favor = 60, Expertise 2`: the sum, as the player adds it up
        let mut test = format!("skill {skill}");
        if modifier != 0 {
            let sign = if modifier < 0 { '-' } else { '+' };
            test.push_str(&format!(" {sign} {}", modifier.unsigned_abs()));
        }
        if favor > 0 {
            test.push_str(&format!(" + {favor_bonus} Favor"));
        }
        if modifier != 0 || favor > 0 {
            test.push_str(&format!(" = {effective_skill}"));
        }
        if expertise > 0 {
            test.push_str(&format!(", Expertise {expertise}"));
        }

        if !self.success {
            return vec![format!("{verdict}, 0 SL ({test})")];
        }

        let mut bonuses = Vec::new();
        if self.expertise_floor {
            bonuses.push(format!("Expertise gives at least {expertise} SL"));
        } else {
            if self.critical {
                bonuses.push("+3 SL for the critical".to_string());
            }
            if self.skill_bonus > 0 {
                bonuses.push(format!("+{} SL for skill over 100", self.skill_bonus));
            }
        }
        let bonuses: String = bonuses.iter().map(|bonus| format!("; {bonus}")).collect();
        vec![format!(
            "{verdict}, {} SL ({test}{bonuses})",
            self.success_levels
        )]
    }
}

/// Resolve one Broken Empires skill test without rolling it. `expertise`
/// is a floor for a successful test's SL (0 for none).
pub fn broken_empires_test_outcome(
    effective_skill: i64,
    expertise: u32,
    roll: i32,
) -> BrokenEmpiresTest {
    let automatic_success = roll <= 5;
    let automatic_failure = roll >= 99;
    let success = automatic_success || (!automatic_failure && i64::from(roll) <= effective_skill);
    let double = (11..100).contains(&roll) && roll / 10 == roll % 10;

    let critical = if success {
        roll == 5 || i64::from(roll) == effective_skill || double
    } else {
        (double && roll < 99)
            || (roll == 99 && effective_skill < 99)
            || (roll == 100 && effective_skill < 100)
    };

    let skill_bonus = if success && effective_skill > 100 {
        i32::try_from(((effective_skill - 100) / 10).max(1)).unwrap_or(i32::MAX)
    } else {
        0
    };
    // Saturating, like the clamp on skill_bonus above: stacked `+ 2147483647`
    // terms overflowed this sum (a panic in debug, a wrapped SL in release).
    let rolled = if success {
        (roll / 10)
            .max(1)
            .saturating_add(skill_bonus)
            .saturating_add(if critical { 3 } else { 0 })
    } else {
        0
    };
    // Expertise only lifts a success; it never turns a failure into one.
    let floor = if success {
        i32::try_from(expertise).unwrap_or(i32::MAX)
    } else {
        0
    };

    BrokenEmpiresTest {
        success,
        critical,
        success_levels: rolled.max(floor),
        skill_bonus,
        expertise_floor: floor > rolled,
    }
}

fn handle_broken_empires_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    if dice.count != 1 || dice.sides != 100 {
        return Err(anyhow!(
            "A Broken Empires test rolls its own d100: write `tbe55`"
        ));
    }

    let mut test = None;
    let mut task_modifier = 0i64;
    let mut favor = 0u32;
    for modifier in &dice.modifiers {
        match modifier {
            // A second `tbe` or `favor` is refused by the parser
            Modifier::BrokenEmpires(skill, expertise) => test = Some((*skill, *expertise)),
            Modifier::BrokenEmpiresFavor(points) => favor = *points,
            Modifier::Add(value) => task_modifier += i64::from(*value),
            Modifier::Subtract(value) => task_modifier -= i64::from(*value),
            // Any other modifier, including another game system's, fails the
            // roll rather than being silently dropped from it.
            _ => {
                return Err(anyhow!(
                    "The Broken Empires skill test only supports difficulty, +N/-N, Favor, and Expertise; it cannot be combined with other modifiers or game systems"
                ));
            }
        }
    }
    let (skill, expertise) = test.ok_or_else(|| anyhow!("Expected Broken Empires modifier"))?;
    let effective_skill = i64::from(skill) + task_modifier + i64::from(favor) * 10;

    let roll = rng.random_range(1..=100);
    let outcome = broken_empires_test_outcome(effective_skill, expertise, roll);
    let notes = outcome.notes(skill, task_modifier, favor, expertise, roll);

    Ok(RollResult {
        individual_rolls: vec![roll],
        kept_rolls: vec![roll],
        total: outcome.success_levels,
        notes,
        ..RollResult::from_dice(&dice)
    })
}

/// Whether a Mothership d% roll succeeds against `target`. Rolled as 1-100,
/// with 100 standing for 00. Player's Survival Guide §4.1: "A roll of 00 is
/// always a Critical Hit and a roll of 99 is always a Critical Failure"; both
/// are doubles. Compared as plain numbers, 00 (100) failed every target and 99
/// succeeded on a target of 99.
fn mothership_success(roll: i32, target: u32) -> bool {
    match roll {
        100 => true,
        99 => false,
        _ => i64::from(roll) <= i64::from(target),
    }
}

fn handle_mothership_roll(dice: DiceRoll, rng: &mut impl Rng) -> Result<RollResult> {
    // Extract Mothership modifier
    let (stat_target, is_advantage_or_disadvantage) = dice
        .modifiers
        .iter()
        .find_map(|m| {
            if let Modifier::Mothership(stat, is_adv) = m {
                Some((*stat, *is_adv))
            } else {
                None
            }
        })
        .ok_or_else(|| anyhow!("Expected Mothership modifier"))?;

    // Determine actual stat value (default to 50 if not specified)
    let stat = stat_target.unwrap_or(50);

    // Validate stat range (the parser checks it too)
    if !(1..=MOTHERSHIP_MAX_TARGET).contains(&stat) {
        return Err(anyhow!(
            "A Mothership stat is 1 to {MOTHERSHIP_MAX_TARGET}, like `ms45`"
        ));
    }

    // Roll the dice (either 1d100 or 2d100)
    let num_dice = if dice.count == 2 { 2 } else { 1 };
    let mut rolls = Vec::new();
    for _ in 0..num_dice {
        let roll = rng.random_range(1..=100);
        rolls.push(roll);
    }

    // Helper function to check if a roll is doubles
    let is_double_digit = |roll: i32| -> bool {
        if roll == 100 {
            return true; // 00 counts as doubles (displayed as 100)
        }
        let tens = roll / 10;
        let ones = roll % 10;
        tens == ones
    };

    // Categorize rolls
    #[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
    // Ordered best to worst. A Critical Failure is an ordinary failure *plus* a
    // Panic Check, so it ranks below a plain failure — Advantage must never
    // select it over one.
    enum RollCategory {
        CritSuccess = 0, // Best
        Success = 1,
        Failure = 2,
        CritFailure = 3, // Worst
    }

    let categorize_roll = |roll: i32| -> RollCategory {
        let is_double = is_double_digit(roll);
        let is_success = mothership_success(roll, stat);

        match (is_success, is_double) {
            (true, true) => RollCategory::CritSuccess,
            (true, false) => RollCategory::Success,
            (false, true) => RollCategory::CritFailure,
            (false, false) => RollCategory::Failure,
        }
    };

    // Select the best roll based on advantage/disadvantage
    let selected_roll = if rolls.len() == 1 {
        rolls[0]
    } else {
        let roll1 = rolls[0];
        let roll2 = rolls[1];
        let cat1 = categorize_roll(roll1);
        let cat2 = categorize_roll(roll2);

        if is_advantage_or_disadvantage {
            // Advantage: prefer better category, then lower value within category
            if cat1 < cat2 {
                roll1
            } else if cat2 < cat1 {
                roll2
            } else {
                // Same category, prefer lower roll
                if roll1 < roll2 { roll1 } else { roll2 }
            }
        } else {
            // Disadvantage: prefer worse category, then higher value within category
            if cat1 > cat2 {
                roll1
            } else if cat2 > cat1 {
                roll2
            } else {
                // Same category, prefer higher roll
                if roll1 > roll2 { roll1 } else { roll2 }
            }
        }
    };

    // Build result
    let selected_category = categorize_roll(selected_roll);
    let is_success = mothership_success(selected_roll, stat);

    // The formatter prints individual + dropped dice, so the unchosen die goes
    // in dropped only, as on every other advantage roll; listed in both, `+ms45`
    // printed three dice. Chosen by position, not value, so a tie still drops one.
    let selected_index = rolls.iter().position(|&r| r == selected_roll).unwrap_or(0);
    let (kept, dropped): (Vec<_>, Vec<_>) = rolls
        .iter()
        .enumerate()
        .partition(|(index, _)| *index == selected_index);

    let mut result = RollResult {
        individual_rolls: kept.into_iter().map(|(_, &r)| r).collect(),
        kept_rolls: vec![selected_roll],
        dropped_rolls: dropped.into_iter().map(|(_, &r)| r).collect(),
        total: selected_roll,
        successes: if is_success { Some(1) } else { None },
        failures: if !is_success { Some(1) } else { None },
        headline_shows_die: true,
        ..RollResult::from_dice(&dice)
    };

    // Add descriptive notes
    if rolls.len() == 2 {
        let mode = if is_advantage_or_disadvantage {
            "Advantage"
        } else {
            "Disadvantage"
        };
        // When the dice differ in kind, say what the other one was: disadvantage
        // keeping 18 over 22 looked wrong until 22 was a critical success
        let other_roll = rolls[0] + rolls[1] - selected_roll;
        let other_category = categorize_roll(other_roll);
        let why = if other_category == selected_category {
            String::new()
        } else {
            let kind = match other_category {
                RollCategory::CritSuccess => "a critical success",
                RollCategory::Success => "a success",
                RollCategory::CritFailure => "a critical failure",
                RollCategory::Failure => "a failure",
            };
            format!("; {other_roll} was {kind}")
        };
        result.notes.push(format!(
            "{mode}: rolled {} and {}, kept {selected_roll} (target {stat} or less{why})",
            rolls[0], rolls[1]
        ));
    } else {
        result.notes.push(format!("Target {stat} or less"));
    }

    // Add result description
    let result_desc = match selected_category {
        RollCategory::CritSuccess => "**CRITICAL SUCCESS**",
        RollCategory::Success => "**SUCCESS**",
        RollCategory::CritFailure => "**CRITICAL FAILURE**",
        RollCategory::Failure => "**FAILURE**",
    };
    result.notes.push(result_desc.to_string());

    Ok(result)
}
