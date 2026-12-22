// tests/game_systems_tests.rs - Game System Specific Tests
//
// This file contains all tests for specific game system mechanics:
// - Game system aliases and expansions
// - System-specific dice mechanics
// - Cross-system compatibility
// - Game system modifiers and edge cases

use dicemaiden_rs::{
    Modifier, RollResult,
    dice::aliases,
    dice::rng::create_seeded_rng,
    dice::roller::{broken_empires_test_outcome, wfrp_test_outcome},
    parse_and_roll, parse_and_roll_with_rng,
};

// ============================================================================
// HELPER FUNCTIONS
// ============================================================================

fn assert_valid(input: &str) {
    let result = parse_and_roll(input);
    assert!(result.is_ok(), "Failed to parse: '{}'", input);
}

fn assert_invalid(input: &str) {
    let result = parse_and_roll(input);
    assert!(result.is_err(), "Expected error for: '{}'", input);
}

/// Roll `input` and return its single result, asserting it parsed and produced
/// exactly one roll.
fn roll_one(input: &str, description: &str) -> RollResult {
    let mut results = parse_and_roll(input)
        .unwrap_or_else(|e| panic!("'{input}' should parse: {description} - {e}"));
    assert_eq!(results.len(), 1, "Should have one result for '{input}'");
    results.remove(0)
}

/// Every die a roll rolled: the ones it kept and the ones it dropped. An
/// advantage roll lists only its chosen die in `individual_rolls`.
fn rolled_dice(result: &RollResult) -> Vec<i32> {
    let mut dice = result.individual_rolls.clone();
    dice.extend(&result.dropped_rolls);
    dice
}

/// Roll `expression` against a fixed seed, returning its single result.
fn roll_at_seed(expression: &str, seed: u64) -> RollResult {
    let mut results = parse_and_roll_with_rng(expression, &mut create_seeded_rng(seed))
        .unwrap_or_else(|e| panic!("'{expression}' should roll at seed {seed}: {e}"));
    assert_eq!(
        results.len(),
        1,
        "'{expression}' should produce one result at seed {seed}"
    );
    results.remove(0)
}

/// Roll `expression` once per seed in `0..seeds`. Systems whose dice the
/// notation cannot pin down — an exploding multiplier, a d100 pair, a panic
/// roll — are checked by sweeping seeds and asserting a property over every
/// outcome that turns up.
fn roll_across_seeds(expression: &str, seeds: u64) -> Vec<RollResult> {
    (0..seeds)
        .map(|seed| roll_at_seed(expression, seed))
        .collect()
}

/// Find the first note containing `needle` and read the number it carries
/// between `prefix` and `suffix` — the multiplier in `STUN (×3)`, the total in
/// `= **9** →`. Several systems report a rolled value only in prose, so a test
/// that wants to check it has to read it back out. Returns `None` when the note
/// is absent, and panics when it is present but malformed.
fn note_with_number<'a>(
    result: &'a RollResult,
    needle: &str,
    prefix: &str,
    suffix: &str,
) -> Option<(&'a str, i32)> {
    let note = result.notes.iter().find(|note| note.contains(needle))?;
    let number = note
        .split_once(prefix)
        .and_then(|(_, rest)| rest.split_once(suffix))
        .and_then(|(value, _)| value.parse().ok())
        .unwrap_or_else(|| {
            panic!("'{note}' should carry a number between '{prefix}' and '{suffix}'")
        });
    Some((note.as_str(), number))
}

/// Roll a `N <expression>` roll set, asserting it produced the N sets its
/// leading digit asks for, each labelled `Set 1`..`Set N`. Returns the sets so
/// callers can add their own system-specific assertions.
fn assert_labelled_roll_sets(expression: &str, description: &str) -> Vec<RollResult> {
    let results = parse_and_roll(expression)
        .unwrap_or_else(|e| panic!("Roll set '{expression}' should work: {description} - {e}"));

    let expected_sets = expression
        .chars()
        .next()
        .and_then(|c| c.to_digit(10))
        .unwrap_or_else(|| panic!("Roll set '{expression}' must start with a set count"))
        as usize;
    assert_eq!(
        results.len(),
        expected_sets,
        "Should have {expected_sets} sets for '{expression}'"
    );

    for (i, roll) in results.iter().enumerate() {
        assert_eq!(
            roll.label,
            Some(format!("Set {}", i + 1)),
            "Each set should have correct label for '{expression}'"
        );
    }

    results
}

/// Assert an alias expands to `expected_expansion` and that rolling the alias
/// behaves the same as rolling the expansion written out by hand.
fn assert_alias_matches_expansion(alias: &str, expected_expansion: &str) {
    assert_eq!(
        aliases::expand_alias(alias),
        Some(expected_expansion.to_string()),
        "Alias '{alias}' should expand to '{expected_expansion}'"
    );

    let alias_roll =
        parse_and_roll(alias).unwrap_or_else(|e| panic!("Alias '{alias}' should roll: {e}"));
    let expansion_roll = parse_and_roll(expected_expansion)
        .unwrap_or_else(|e| panic!("Expansion '{expected_expansion}' should roll: {e}"));

    assert_eq!(
        alias_roll.len(),
        expansion_roll.len(),
        "Alias and expansion should have same result count for '{alias}'"
    );
    assert_eq!(
        alias_roll[0].successes.is_some(),
        expansion_roll[0].successes.is_some(),
        "Alias and expansion should have same success counting behavior for '{alias}'"
    );
}

/// Assert an alias expands to `expected_expansion`, rolls, and counts successes.
fn assert_success_alias(alias: &str, expected_expansion: &str, description: &str) -> RollResult {
    assert_eq!(
        aliases::expand_alias(alias),
        Some(expected_expansion.to_string()),
        "Alias '{alias}' should expand to '{expected_expansion}': {description}"
    );

    let roll = roll_one(alias, description);
    assert!(
        roll.successes.is_some(),
        "Roll '{alias}' should have success counting"
    );
    roll
}

/// Assert an advantage/disadvantage expression keeps and drops the expected
/// number of dice.
fn assert_kept_and_dropped(
    expression: &str,
    expected_kept: usize,
    expected_dropped: usize,
) -> RollResult {
    let mut results = parse_and_roll(expression).expect("expression should roll");
    let result = results.remove(0);

    assert_eq!(
        result.individual_rolls.len(),
        expected_kept,
        "'{expression}' should keep {expected_kept} dice"
    );
    assert_eq!(
        result.dropped_rolls.len(),
        expected_dropped,
        "'{expression}' should drop {expected_dropped} dice"
    );
    result
}

/// Aliases already claimed by other game systems, checked against whenever a
/// system's own tokens are verified to be collision-free.
const EXISTING_ALIAS_PATTERNS: &[&str] = &[
    "mm", "mnm", "sw", "cod", "wod", "ex", "alien", "vtm", "lf", "cs", "sp", "dd", "yz", "wh",
    "ed", "snm", "gb", "gbs", "hs", "dh", "cpr", "cpd", "wit", "wfrp", "df", "age", "attack",
    "skill", "save",
];

/// Assert a system's tokens share no prefix with any other system's, in either
/// direction. The parser matches modifiers by prefix, so an overlap silently
/// reroutes an unrelated roll.
fn assert_no_prefix_conflicts(system: &str, patterns: &[&str], existing_patterns: &[&str]) {
    for pattern in patterns {
        let bare = pattern.trim_start_matches(['+', '-']);
        for existing in existing_patterns {
            assert!(
                !pattern.starts_with(existing) && !existing.starts_with(bare),
                "{system} pattern '{pattern}' conflicts with existing pattern '{existing}'"
            );
        }
    }
}

// ============================================================================
// COMPREHENSIVE GAME SYSTEM TESTS
// ============================================================================

// ============================================================================
// ALIAS EXPANSION TESTS
// ============================================================================

#[test]
fn test_alias_expansions() {
    // Test that aliases expand correctly
    let alias_tests = vec![
        ("4cod", Some("4d10 t8 ie10")),
        ("4codr", Some("4d10 t8 ie10 r7")),
        ("4wod8", Some("4d10 f1 t8")),
        ("sr6", Some("6d6 t5 shadowrun6")),
        ("3df", Some("3d3 fudge")),
        ("age", Some("2d6 + 1d6")),
        ("+d20", Some("2d20 k1")),
        ("-d20", Some("2d20 kl1")),
        ("+d%", Some("2d10 kl1 * 10 + 1d10 - 10")),
        ("-d%", Some("2d10 k1 * 10 + 1d10 - 10")),
        ("dndstats", Some("6 4d6 k3")),
        ("invalid_alias", None),
        ("1d6l", Some("1d6 t4f1ie6")),
        ("8d6l", Some("7d6 t4 + 1d6 t4f1ie6")),
        ("12d6l", Some("11d6 t4 + 1d6 t4f1ie6")),
        ("4wod8c", Some("4d10 f1 t8 c")),
        ("5wod6c", Some("5d10 f1 t6 c")),
        ("6wod7c + 3", Some("6d10 f1 t7 c + 3")),
        ("vtm5h2", Some("5d10 vtm5p5h2")),
        ("vtm7h2", Some("7d10 vtm5p7h2")),
        ("vtm8h0", Some("8d10 vtm5p8h0")),
        ("vtm10h3", Some("10d10 vtm5p10h3")),
        ("2lf4", Some("2d6 lf4")),
        ("2lf4l", Some("2d6 lf4l")),
        ("2lf4f", Some("2d6 lf4f")),
        ("3lf2", Some("3d6 lf2")),
        ("1lf5", Some("1d6 lf5")),
        ("a5e +5 ex1", Some("1d20+5 + 1d4")),
        ("a5e +7 ex2", Some("1d20+7 + 1d6")),
        ("a5e +3 ex3", Some("1d20+3 + 1d8")),
        ("+a5e +5 ex1", Some("2d20 k1+5 + 1d4")),
        ("-a5e +5 ex1", Some("2d20 kl1+5 + 1d4")),
        ("a5e ex1", Some("1d20 + 1d4")),
        ("attack", Some("1d20")),
        ("skill", Some("1d20")),
        ("save", Some("1d20")),
        ("gb", Some("1d20 gb")),
        ("gbs", Some("1d20 gbs")),
        ("4df", Some("4d3 fudge")),
        ("dh", Some("1d10 ie10 dh")),
        ("hsn", Some("1d6 hsn")),
        ("hsk", Some("1d6 hsk")),
        ("hsh", Some("3d6 hsh")),
        ("sw8", Some("2d1 sw8")),
        ("cs 5", Some("1d20 cs5")),
        ("alien4", Some("4d6 alien")),
    ];

    for (alias, expected) in alias_tests {
        let result = aliases::expand_alias(alias);
        match expected {
            Some(expansion) => assert_eq!(
                result,
                Some(expansion.to_string()),
                "Alias '{}' should expand to '{}'",
                alias,
                expansion
            ),
            None => assert_eq!(result, None, "Alias '{}' should not expand", alias),
        }
    }
}

// ============================================================================
// SPECIFIC SYSTEM MECHANICS
// ============================================================================

/// The wild die rides in as `+ 1d6 t4f1ie6`: it counts 4-6 like the rest,
/// explodes on 6, and each 1 on it costs a success (roll_syntax.md). Before,
/// pools of 2+ dice dropped the wild die's own count, so its 1 never did.
#[test]
fn test_d6_legends_wild_die_one_costs_a_success() {
    for alias in ["2d6l", "3d6l", "8d6l", "12d6l"] {
        let results = roll_across_seeds(alias, 300);
        let mut wild_ones_seen = 0;
        for result in &results {
            let count = |rolls: &[i32], wanted: fn(&i32) -> bool| {
                rolls.iter().filter(|roll| wanted(roll)).count() as i32
            };
            let regular = &result.dice_groups[0].rolls;
            let wild = &result.dice_groups[1].rolls;
            let wild_ones = count(wild, |&roll| roll == 1);
            wild_ones_seen += wild_ones;
            let expected =
                count(regular, |&roll| roll >= 4) + count(wild, |&roll| roll >= 4) - wild_ones;
            assert_eq!(
                result.successes,
                Some(expected),
                "{alias}: regular {regular:?}, wild {wild:?}"
            );
        }
        assert!(
            wild_ones_seen > 0,
            "{alias}: no seed rolled a 1 on the wild die"
        );
    }
}

/// The glitch pool is the dice written: the `sr#` count plus every `+ NdS`
/// operand's count. Dice an explosion adds don't grow it (as in 2.1.3) but
/// their 1s count, and so do the 1s of added dice that carry their own target
/// (`sr6 + 2d6 t5` glitches exactly as `sr8`). A critical glitch is judged on
/// the hits rolled (5s and 6s), before math moves the success count:
/// `sr6 + 1` with no hits is still critical.
#[test]
fn test_shadowrun_glitch_matches_pool_and_hits() {
    // (expression, dice written, explodes)
    let cases = vec![
        ("sr6", 6, false),
        ("sr2 + 4d6", 6, false),
        ("sr6 + 2d6", 8, false),
        ("sr6 + 2d6 t5", 8, false),
        ("sr4 + 1d6 t5 + 1d6 t5", 6, false),
        ("sr6 + 2", 6, false),
        ("sr6 + 1", 6, false),
        ("sr6 - 1", 6, false),
        ("sr3 * 2", 3, false),
        ("sr6 e6", 6, true),
        ("sr3 e6", 3, true),
        ("sr5 ie6", 5, true),
    ];
    for (expression, written_pool, explodes) in cases {
        let results = roll_across_seeds(expression, 1000);
        let mut glitches = 0;
        let mut explosions_changed_the_verdict = 0;
        for result in &results {
            let pool: Vec<i32> = result
                .kept_rolls
                .iter()
                .chain(&result.self_counted_operand_rolls)
                .copied()
                .collect();
            let ones = pool.iter().filter(|&&roll| roll == 1).count();
            let glitched = ones > written_pool / 2;
            if glitched != (ones > pool.len() / 2) {
                explosions_changed_the_verdict += 1;
            }
            let note = result.notes.iter().find(|note| note.contains("GLITCH"));
            assert_eq!(
                note.is_some(),
                glitched,
                "{expression}: {ones} ones in {pool:?}"
            );
            if let Some(note) = note {
                glitches += 1;
                let hits = pool.iter().filter(|&&roll| roll >= 5).count();
                assert_eq!(
                    note.contains("CRITICAL"),
                    hits == 0,
                    "{expression}: {hits} hits but note {note:?}"
                );
            }
        }
        assert!(glitches > 0, "{expression}: no seed glitched");
        assert_eq!(
            explosions_changed_the_verdict > 0,
            explodes,
            "{expression}: no seed tells the written pool from the dice rolled"
        );
    }
}

#[test]
fn test_savage_worlds_mechanics() {
    // Test Savage Worlds specific behavior
    let result = parse_and_roll("sw8").unwrap();
    assert_eq!(result.len(), 1);

    // Should have trait and wild die notes
    let has_trait_note = result[0]
        .notes
        .iter()
        .any(|note| note.contains("Trait die") || note.contains("Wild die"));
    assert!(
        has_trait_note,
        "Savage Worlds should have trait/wild die notes"
    );

    // Test with roll sets
    let result = parse_and_roll("3 sw8").unwrap();
    assert_eq!(result.len(), 3);
    for roll in &result {
        assert!(roll.label.as_ref().unwrap().starts_with("Set "));
    }
}

#[test]
fn test_cyberpunk_red_damage_expansion() {
    // `cpd` is the damage roll: Nd6 summed straight, with no explosion.
    let cases = vec![
        ("cpd1", "1d6 cpd"),
        ("cpd3", "3d6 cpd"),
        ("cpd10", "10d6 cpd"),
        ("cpd4 + 2", "4d6 cpd + 2"),
        ("cpd4+2", "4d6 cpd +2"),
        ("cpd5 - 1", "5d6 cpd - 1"),
    ];

    for (input, expected) in cases {
        assert_eq!(
            aliases::expand_alias(input),
            Some(expected.to_string()),
            "'{input}' should expand to '{expected}'"
        );
    }
}

#[test]
fn test_cyberpunk_red_damage_mechanics() {
    // The total stays a plain sum: the table subtracts armor SP from it, so the
    // Critical Injury's 5 bonus damage (which ignores armor) is never added in.
    let mut saw_critical_injury = false;

    for roll in &roll_across_seeds("cpd6", 60) {
        assert_eq!(roll.individual_rolls.len(), 6);
        assert!(
            roll.individual_rolls
                .iter()
                .all(|&die| (1..=6).contains(&die))
        );
        assert!(
            roll.successes.is_none(),
            "cpd is a damage total, not a pool"
        );

        let sum: i32 = roll.individual_rolls.iter().sum();
        assert_eq!(
            roll.total, sum,
            "cpd total must be the plain sum of the d6s"
        );

        let sixes = roll
            .individual_rolls
            .iter()
            .filter(|&&die| die == 6)
            .count();
        let has_note = roll
            .notes
            .iter()
            .any(|note| note.contains("CRITICAL INJURY"));
        assert_eq!(
            sixes >= 2,
            has_note,
            "Critical Injury fires exactly on 2+ sixes: {roll:?}"
        );

        if has_note {
            saw_critical_injury = true;
            assert!(
                roll.notes
                    .iter()
                    .any(|note| note.contains("Critical Injury table:")),
                "a Critical Injury must roll 2d6 for the table: {roll:?}"
            );
        }
    }

    assert!(
        saw_critical_injury,
        "60 seeds of 6d6 should include a Critical Injury"
    );
}

#[test]
fn test_cyberpunk_red_damage_single_die_never_crits() {
    // One die cannot show two 6s, so `cpd1` can never inflict a Critical Injury.
    for roll in roll_across_seeds("cpd1", 30) {
        assert!(
            !roll
                .notes
                .iter()
                .any(|note| note.contains("CRITICAL INJURY")),
            "1d6 cannot crit: {roll:?}"
        );
    }
}

#[test]
fn test_cyberpunk_red_damage_autofire_multiplier() {
    // Autofire is 2d6 x multiplier, and RAW checks the raw 2d6 for double 6s
    // before multiplying - so the crit check must not see the multiplied total.
    let mut saw_double_six = false;

    for roll in &roll_across_seeds("cpd2 * 3", 120) {
        let sum: i32 = roll.individual_rolls.iter().sum();
        assert_eq!(
            roll.total,
            sum * 3,
            "multiplier applies to the damage total"
        );

        let sixes = roll
            .individual_rolls
            .iter()
            .filter(|&&die| die == 6)
            .count();
        assert_eq!(
            sixes == 2,
            roll.notes
                .iter()
                .any(|note| note.contains("CRITICAL INJURY")),
            "double 6s crit regardless of the multiplier: {roll:?}"
        );
        saw_double_six |= sixes == 2;
    }

    assert!(saw_double_six, "120 seeds of 2d6 should include double 6s");
}

#[test]
fn test_cyberpunk_red_damage_comments_and_sets() {
    // Comments
    let result = parse_and_roll("cpd5 ! heavy pistol").unwrap();
    assert_eq!(result[0].comment.as_deref(), Some("heavy pistol"));

    // Roll sets - an area attack crits each target separately
    let result = parse_and_roll("3 cpd6").unwrap();
    assert_eq!(result.len(), 3);
    for roll in &result {
        assert!(roll.label.as_ref().unwrap().starts_with("Set "));
        assert_eq!(roll.individual_rolls.len(), 6);
    }
}

#[test]
fn test_cyberpunk_red_prefix_regression() {
    // `cpd` shares two characters with `cpr` and one with `c` (cancel), both of
    // which the parser matches by prefix. Pin all three plus the neighbouring
    // `cd` (Conan combat) so a future token cannot silently steal one.
    let cases = vec![
        ("cpd3", "3d6 cpd"),
        ("cpr", "1d10 cpr"),
        ("cpr + 5", "1d10 cpr + 5"),
    ];

    for (input, expected) in cases {
        assert_eq!(
            aliases::expand_alias(input),
            Some(expected.to_string()),
            "'{input}' should expand to '{expected}'"
        );
    }

    for input in ["cpd3", "cpr", "cd4", "4wod8c", "conan3cd4"] {
        assert_valid(input);
    }
}

#[test]
fn test_wfrp_success_level_table() {
    // (target, roll, success, success levels)
    let cases = vec![
        // Success Levels are the tens digit of the target minus the tens of the roll
        (67, 22, true, 4),
        (67, 30, true, 3),
        (67, 65, true, 0),
        (67, 68, false, 0),
        (67, 88, false, -2),
        (39, 40, false, -1),
        (50, 50, true, 0),
        (50, 51, false, 0),
        (20, 95, false, -7),
        // 01-05 always succeeds, with at least +1 SL
        (5, 3, true, 1),
        (5, 5, true, 1),
        (99, 1, true, 9),
        (0, 1, true, 1),
        // 96-00 always fails, with at most -1 SL
        (100, 96, false, -1),
        (100, 100, false, -1),
        (99, 99, false, -1),
    ];

    for (target, roll, success, success_levels) in cases {
        let outcome = wfrp_test_outcome(target, roll);
        assert_eq!(
            (outcome.success, outcome.success_levels),
            (success, success_levels),
            "target {target}, roll {roll}"
        );
    }
}

#[test]
fn test_wfrp_zero_success_levels_keep_their_sign() {
    // WFRP distinguishes +0 (scraped a success) from -0 (missed on the ones
    // digit), which the integer total cannot carry on its own.
    let scraped = wfrp_test_outcome(67, 65);
    assert!(scraped.success);
    assert_eq!(scraped.signed_success_levels(), "+0");

    let missed = wfrp_test_outcome(67, 68);
    assert!(!missed.success);
    assert_eq!(missed.signed_success_levels(), "-0");

    assert_eq!(wfrp_test_outcome(67, 22).signed_success_levels(), "+4");
    assert_eq!(wfrp_test_outcome(67, 88).signed_success_levels(), "-2");
}

#[test]
fn test_wfrp_success_level_sign_matches_outcome() {
    // Across every target and roll, a success never reports negative SL and a
    // failure never reports positive SL.
    for target in 0..=200 {
        for roll in 1..=100 {
            let outcome = wfrp_test_outcome(target, roll);
            if outcome.success {
                assert!(
                    outcome.success_levels >= 0,
                    "target {target}, roll {roll} succeeded with {} SL",
                    outcome.success_levels
                );
            } else {
                assert!(
                    outcome.success_levels <= 0,
                    "target {target}, roll {roll} failed with {} SL",
                    outcome.success_levels
                );
            }
        }
    }
}

#[test]
fn test_wfrp_doubles_are_astounding() {
    // Doubles are Astounding Success or Failure - a Critical or Fumble in
    // combat - independently of the Success Levels.
    for roll in [11, 22, 33, 44, 55, 66, 77, 88, 99, 100] {
        assert!(
            wfrp_test_outcome(50, roll).is_double,
            "{roll} should be a double (100 stands in for 00)"
        );
    }

    for roll in [1, 12, 21, 45, 67, 90, 98] {
        assert!(
            !wfrp_test_outcome(50, roll).is_double,
            "{roll} should not be a double"
        );
    }
}

#[test]
fn test_wfrp_automatic_bands() {
    for roll in 1..=5 {
        let outcome = wfrp_test_outcome(10, roll);
        assert!(outcome.is_automatic && outcome.success, "roll {roll}");
        assert!(outcome.success_levels >= 1, "roll {roll} floors at +1 SL");
    }

    for roll in 96..=100 {
        let outcome = wfrp_test_outcome(90, roll);
        assert!(outcome.is_automatic && !outcome.success, "roll {roll}");
        assert!(outcome.success_levels <= -1, "roll {roll} caps at -1 SL");
    }

    // Outside the bands the target decides
    for roll in [6, 50, 95] {
        assert!(!wfrp_test_outcome(50, roll).is_automatic, "roll {roll}");
    }
}

#[test]
fn test_wfrp_alias_expansion() {
    // Difficulty modifiers adjust the target, not the roll: WFRP is roll-under,
    // so they are folded into the target when the alias expands.
    let cases = vec![
        ("wfrp67", "1d100 wfrp67"),
        ("wfrp1", "1d100 wfrp1"),
        ("wfrp100", "1d100 wfrp100"),
        ("wfrp67 + 20", "1d100 wfrp87"),
        ("wfrp67+20", "1d100 wfrp87"),
        ("wfrp67 - 30", "1d100 wfrp37"),
        ("wfrp90 + 20", "1d100 wfrp110"),
        // A Very Hard test of a weak skill floors at 0: only an 01-05 succeeds
        ("wfrp10 - 30", "1d100 wfrp0"),
    ];

    for (input, expected) in cases {
        assert_eq!(
            aliases::expand_alias(input),
            Some(expected.to_string()),
            "'{input}' should expand to '{expected}'"
        );
    }

    // A bare Characteristic or Skill outside 1-100 is not a legal target
    assert_eq!(aliases::expand_alias("wfrp0"), None);
    assert_eq!(aliases::expand_alias("wfrp101"), None);
}

#[test]
fn test_wfrp_roll_behavior() {
    let (mut saw_success, mut saw_failure, mut saw_double) = (false, false, false);

    for roll in &roll_across_seeds("wfrp67", 120) {
        assert_eq!(roll.individual_rolls.len(), 1);
        let die = roll.individual_rolls[0];
        assert!((1..=100).contains(&die), "d100 out of range: {die}");

        // The total is the Success Level, and the notes carry the verdict
        let outcome = wfrp_test_outcome(67, die);
        assert_eq!(roll.total, outcome.success_levels, "die {die}");
        assert!(roll.successes.is_none(), "SL is not a success count");
        assert!(roll.failures.is_none());

        let verdict = &roll.notes[0];
        assert!(
            verdict.contains("SUCCESS") || verdict.contains("FAILURE"),
            "missing verdict: {verdict}"
        );
        assert!(
            verdict.contains(&format!("{} SL", outcome.signed_success_levels())),
            "note should carry the signed SL: {verdict}"
        );
        assert!(verdict.contains("target 67"));

        assert_eq!(
            outcome.is_double,
            roll.notes.iter().any(|note| note.contains("ASTOUNDING")),
            "doubles note should track the die: {die}"
        );

        saw_success |= outcome.success;
        saw_failure |= !outcome.success;
        saw_double |= outcome.is_double;
    }

    assert!(
        saw_success && saw_failure && saw_double,
        "120 seeds of wfrp67 should include a success, a failure and a double"
    );
}

#[test]
fn test_wfrp_comments_and_sets() {
    let result = parse_and_roll("wfrp67 ! perception test").unwrap();
    assert_eq!(result[0].comment.as_deref(), Some("perception test"));

    let result = parse_and_roll("3 wfrp45").unwrap();
    assert_eq!(result.len(), 3);
    for roll in &result {
        assert!(roll.label.as_ref().unwrap().starts_with("Set "));
        assert_eq!(roll.individual_rolls.len(), 1);
    }

    assert_valid("p wfrp67");
    assert_valid("s wfrp67");
    assert_valid("wfrp67 ; wfrp30");
}

#[test]
fn test_wfrp_prefix_regression() {
    // `wfrp` shares its first letter with several tokens the parser matches by
    // prefix. Pin them so a future `w` token cannot silently steal one.
    for input in [
        "wfrp67", "wng 4d6", "wit", "ww3", "ww4c2", "bnw3", "sw8", "4wod8", "3wh4+",
    ] {
        assert_valid(input);
    }

    assert_eq!(
        aliases::expand_alias("wit"),
        Some("1d10 wit".to_string()),
        "wfrp must not disturb the Witcher alias"
    );
}

#[test]
fn test_broken_empires_outcomes() {
    // (skill, roll, success, critical, success levels)
    let cases = vec![
        (1, 3, true, false, 1),
        (50, 5, true, true, 4),
        (50, 8, true, false, 1),
        (50, 11, true, true, 4),
        (50, 42, true, false, 4),
        (65, 65, true, true, 9),
        (80, 77, true, true, 10),
        (50, 51, false, false, 0),
        (50, 55, false, true, 0),
        (80, 99, false, true, 0),
        (99, 99, false, false, 0),
        (99, 100, false, true, 0),
        (100, 100, false, false, 0),
        // Effective skills over 100 add their excess Score (the tens digit of
        // skill - 100, minimum 1) to every successful roll's SL.
        (101, 42, true, false, 5),
        (105, 83, true, false, 9),
        (109, 11, true, true, 5),
        (110, 83, true, false, 9),
        (119, 83, true, false, 9),
        (120, 83, true, false, 10),
        (105, 99, false, false, 0),
        (110, 100, false, false, 0),
        (i64::from(u32::MAX), 100, false, false, 0),
    ];

    for (skill, roll, success, critical, success_levels) in cases {
        let outcome = broken_empires_test_outcome(skill, 0, roll);
        assert_eq!(
            (outcome.success, outcome.critical, outcome.success_levels),
            (success, critical, success_levels),
            "skill {skill}, roll {roll}"
        );
    }
}

#[test]
fn test_broken_empires_expertise_outcomes() {
    // Expertise is a floor for a successful roll's final SL, not an additive
    // bonus. A critical's +3 SL can therefore beat the expertise floor.
    let cases = vec![
        // (skill, expertise, roll, success, critical, success levels)
        (65, 4, 12, true, false, 4),
        (45, 2, 11, true, true, 4),
        (45, 4, 11, true, true, 4),
        (65, 2, 42, true, false, 4),
        (10, 4, 12, false, false, 0),
    ];

    for (skill, expertise, roll, success, critical, success_levels) in cases {
        let outcome = broken_empires_test_outcome(skill, expertise, roll);
        assert_eq!(
            (outcome.success, outcome.critical, outcome.success_levels),
            (success, critical, success_levels),
            "skill {skill}, expertise {expertise}, roll {roll}"
        );
    }
}

#[test]
fn test_broken_empires_expertise_syntax() {
    for (alias, expansion) in [
        ("tbe65e1", "1d100 tbe65e1"),
        ("tbe65e4", "1d100 tbe65e4"),
        ("tbe98e9", "1d100 tbe98e9"),
        ("tbe98e10", "1d100 tbe98e10"),
        ("tbe60e3 hard favor2 +5", "1d100 tbe60e3 -20 +5 favor2"),
        ("tbe60e3 +5 favor2 hard", "1d100 tbe60e3 -20 +5 favor2"),
    ] {
        assert_alias_matches_expansion(alias, expansion);
    }

    let floor = roll_at_seed("tbe65e4", 42);
    assert_eq!(floor.individual_rolls, vec![14]);
    assert_eq!(floor.total, 4);
    assert!(floor.notes[0].contains("Expertise 4"));
    assert!(
        floor.notes[0].contains("Expertise gives at least 4 SL"),
        "{:?}",
        floor.notes
    );

    let high_expertise = roll_at_seed("tbe98e9", 42);
    assert_eq!(high_expertise.individual_rolls, vec![14]);
    assert_eq!(high_expertise.total, 9);
    assert!(high_expertise.notes[0].contains("Expertise 9"));

    let uncapped_expertise = roll_at_seed("tbe98e10", 42);
    assert_eq!(uncapped_expertise.total, 10);

    let commented = roll_one("tbe65e2 ! careful search", "TBE Expertise comment");
    assert_eq!(commented.comment.as_deref(), Some("careful search"));
    assert_labelled_roll_sets("3 tbe65e2", "TBE Expertise roll sets");

    assert_valid("1d6 e6");
    assert_valid("ex1");
    assert_valid("tbe98e2147483647");
    assert_invalid("tbe65e0");
    assert_invalid("tbe98e2147483648");
    assert_invalid("tbe65 expertise4");
    // Expertise is attached to the skill; a spaced `e4` would be explode.
    assert_invalid("tbe65 e4");
    assert_invalid("tbe65 hard e4");
}

#[test]
fn test_broken_empires_difficulty_modifiers() {
    let aliases = [
        ("tbe60 simple", "1d100 tbe60 +20"),
        ("tbe60 easy", "1d100 tbe60 +10"),
        ("tbe60 medium", "1d100 tbe60"),
        ("tbe60 challenging", "1d100 tbe60 -10"),
        ("tbe60 hard", "1d100 tbe60 -20"),
        ("tbe60 severe", "1d100 tbe60 -30"),
        ("tbe60-15", "1d100 tbe60 -15"),
        ("tbe60 - 15", "1d100 tbe60 -15"),
        ("tbe60+25", "1d100 tbe60 +25"),
        ("tbe60 hard +5", "1d100 tbe60 -20 +5"),
        ("tbe60 +5 hard", "1d100 tbe60 -20 +5"),
    ];

    for (alias, expansion) in aliases {
        assert_alias_matches_expansion(alias, expansion);
    }

    let medium = roll_at_seed("tbe20 medium", 42);
    let challenging = roll_at_seed("tbe20 challenging", 42);
    let manual = roll_at_seed("tbe20-10", 42);
    assert_eq!(medium.individual_rolls, vec![14]);
    assert_eq!(medium.total, 1, "14 succeeds against effective skill 20");
    assert_eq!(challenging.total, 0, "14 fails against effective skill 10");
    assert_eq!(manual.total, challenging.total);
    assert!(challenging.notes[0].contains("skill 20 - 10 = 10"));

    let combined = roll_at_seed("tbe60 hard +5", 42);
    assert_eq!(combined.individual_rolls, vec![14]);
    assert!(combined.notes[0].contains("skill 60 - 15 = 45"));

    let commented = roll_one("tbe60 hard ! melee attack", "named difficulty comment");
    assert_eq!(commented.comment.as_deref(), Some("melee attack"));
    assert_labelled_roll_sets("3 tbe60 hard", "named TBE difficulty roll sets");

    let exact = broken_empires_test_outcome(45, 0, 45);
    assert!(exact.success && exact.critical);
    assert_eq!(exact.success_levels, 7);

    assert_invalid("tbe60 impossible");
}

#[test]
fn test_broken_empires_favor() {
    for (alias, expansion) in [
        ("tbe60 favor1", "1d100 tbe60 favor1"),
        ("tbe60 favor2", "1d100 tbe60 favor2"),
        ("tbe60 favor3", "1d100 tbe60 favor3"),
        ("tbe60 hard favor2", "1d100 tbe60 -20 favor2"),
        ("tbe60-15 favor1", "1d100 tbe60 -15 favor1"),
        ("tbe60 favor2 hard", "1d100 tbe60 -20 favor2"),
        ("tbe60 hard +5 favor2", "1d100 tbe60 -20 +5 favor2"),
        ("tbe60 hard favor2 +5", "1d100 tbe60 -20 +5 favor2"),
        ("tbe60 +5 hard favor2", "1d100 tbe60 -20 +5 favor2"),
        ("tbe60 +5 favor2 hard", "1d100 tbe60 -20 +5 favor2"),
        ("tbe60 favor2 hard +5", "1d100 tbe60 -20 +5 favor2"),
        ("tbe60 favor2 +5 hard", "1d100 tbe60 -20 +5 favor2"),
    ] {
        assert_alias_matches_expansion(alias, expansion);
    }

    let without_favor = roll_at_seed("tbe1", 42);
    let with_favor = roll_at_seed("tbe1 favor2", 42);
    assert_eq!(without_favor.individual_rolls, vec![14]);
    assert_eq!(with_favor.individual_rolls, vec![14]);
    assert_eq!(without_favor.total, 0, "14 fails against skill 1");
    assert_eq!(
        with_favor.total, 1,
        "14 succeeds against effective skill 21"
    );
    assert!(with_favor.notes[0].contains("skill 1 + 20 Favor = 21"));

    let stacked = roll_at_seed("tbe20 hard favor2", 42);
    assert_eq!(stacked.total, 1, "Favor offsets the Hard task modifier");
    assert!(stacked.notes[0].contains("skill 20 - 20 + 20 Favor = 20"));

    let commented = roll_one("tbe60 favor1 ! aided research", "Favor comment");
    assert_eq!(commented.comment.as_deref(), Some("aided research"));
    assert_labelled_roll_sets("3 tbe60 favor3", "TBE Favor roll sets");
    let reordered = roll_one(
        "tbe60 favor2 hard +5 ! defended strike",
        "reordered TBE options with a comment",
    );
    assert_eq!(reordered.comment.as_deref(), Some("defended strike"));
    assert_labelled_roll_sets(
        "3 tbe60 +5 favor2 hard",
        "reordered TBE options in roll sets",
    );

    for invalid in [
        "tbe60 favor0",
        "tbe60 favor4",
        "1d100 tbe60 favor0",
        "1d100 tbe60 favor4",
        "1d100 tbe60 favor1 favor2",
        "1d100 favor2",
        "1d100 wfrp60 favor2",
        "1d100 ms60 favor2",
        "1d100 wfrp60 tbe60 favor2",
        "tbe60 hard easy",
    ] {
        assert_invalid(invalid);
    }
}

#[test]
fn test_broken_empires_alias_and_boundaries() {
    for (alias, expansion) in [
        ("tbe1", "1d100 tbe1"),
        ("tbe50", "1d100 tbe50"),
        ("TBE65", "1d100 tbe65"),
        ("tbe100", "1d100 tbe100"),
        ("tbe110", "1d100 tbe110"),
        ("tbe4294967295", "1d100 tbe4294967295"),
    ] {
        assert_alias_matches_expansion(alias, expansion);
    }

    for invalid in ["tbe", "tbe0", "1d100 tbe0"] {
        assert_invalid(invalid);
    }

    assert_valid("1d100 tbe110");
    let over_100 = roll_at_seed("tbe110", 42);
    assert_eq!(over_100.total, 2);
    assert!(
        over_100.notes[0].contains("+1 SL for skill over 100"),
        "{:?}",
        over_100.notes
    );

    for wrong_dice in ["2d100 tbe65", "1d20 tbe65"] {
        assert_invalid(wrong_dice);
    }
}

#[test]
fn test_broken_empires_roll_behavior() {
    for result in roll_across_seeds("tbe65", 25) {
        let die = result.individual_rolls[0];
        let outcome = broken_empires_test_outcome(65, 0, die);

        assert_eq!(result.total, outcome.success_levels, "die {die}");
        assert!(result.successes.is_none(), "SL is not a success count");
        assert_eq!(
            result.notes.iter().any(|note| note.contains("CRITICAL")),
            outcome.critical,
            "die {die}"
        );
        assert!(
            result.notes[0].contains(if outcome.success {
                "SUCCESS"
            } else {
                "FAILURE"
            }),
            "die {die}: {:?}",
            result.notes
        );
    }
}

#[test]
fn test_broken_empires_comments_sets_and_prefixes() {
    let result = roll_one("tbe65 ! perception", "commented TBE test");
    assert_eq!(result.comment.as_deref(), Some("perception"));

    assert_labelled_roll_sets("3 tbe45", "TBE roll sets");
    for expression in ["tbe65", "1d100 tbe65", "1d6 tl6", "tdh4", "1d6 t4"] {
        assert_valid(expression);
    }

    assert_no_prefix_conflicts("The Broken Empires", &["tbe"], EXISTING_ALIAS_PATTERNS);
}

#[test]
fn test_d10_critical_tails() {
    // Cyberpunk Red and Witcher roll 1d10: a 10 adds another d10 and a 1
    // subtracts one. Witcher keeps adding while the added die shows 10;
    // Cyberpunk Red adds once. (expression, whether a critical success chains)
    //
    // A critical failure subtracts its die via a "subtract" dice group, which
    // already renders the minus sign. The subtracted die must therefore be
    // stored positive: a negative printed "- [-3]", and a subtracted 1 hit the
    // `-1` Marvel-logo sentinel in format_dice_groups and printed "**M**".
    for (expression, chains) in [("cpr", false), ("wit", true)] {
        let (mut saw_success, mut saw_failure, mut saw_chain) = (false, false, false);

        for roll in roll_across_seeds(expression, 400) {
            let output = roll.to_string();
            assert!(
                !output.contains("**M**") && !output.contains("`[-"),
                "'{expression}' printed a negative die or the Marvel logo: {output}"
            );
            assert!(
                roll.individual_rolls.iter().all(|&d| (1..=10).contains(&d)),
                "'{expression}' individual rolls should be d10 faces: {roll:?}"
            );
            assert!(
                roll.successes.is_none(),
                "'{expression}' is a total, not a pool"
            );

            let (&first, tail) = roll
                .individual_rolls
                .split_first()
                .expect("a d10 was rolled");
            let tail_sum: i32 = tail.iter().sum();
            let has_note = |needle: &str| roll.notes.iter().any(|n| n.contains(needle));

            match first {
                10 => {
                    saw_success = true;
                    assert_eq!(roll.total, 10 + tail_sum, "'{expression}': {roll:?}");
                    assert!(has_note("CRITICAL SUCCESS"), "'{expression}': {roll:?}");
                    let (&last, chained) = tail.split_last().expect("a 10 adds a die");
                    if chains {
                        // The chain stops on the first added die that is not a 10
                        assert!(
                            last != 10 && chained.iter().all(|&d| d == 10),
                            "'{expression}' stopped adding at the wrong die: {roll:?}"
                        );
                        saw_chain |= !chained.is_empty();
                    } else {
                        assert!(chained.is_empty(), "'{expression}' adds once: {roll:?}");
                    }
                }
                1 => {
                    saw_failure = true;
                    assert_eq!(roll.total, 1 - tail_sum, "'{expression}': {roll:?}");
                    assert!(has_note("CRITICAL FAILURE"), "'{expression}': {roll:?}");
                    assert!(
                        output.contains(" - `["),
                        "'{expression}' critical failure should subtract a group: {output}"
                    );
                    assert!(!tail.is_empty(), "a 1 subtracts a die: {roll:?}");
                    if !chains {
                        assert_eq!(tail.len(), 1, "'{expression}' subtracts once: {roll:?}");
                    }
                }
                _ => {
                    assert!(
                        tail.is_empty(),
                        "'{expression}' rolled extra dice: {roll:?}"
                    );
                    assert_eq!(roll.total, first, "'{expression}': {roll:?}");
                    assert!(roll.notes.is_empty(), "'{expression}': {roll:?}");
                }
            }
        }

        assert!(
            saw_success && saw_failure,
            "400 seeds of '{expression}' should include both criticals"
        );
        assert_eq!(
            saw_chain, chains,
            "400 seeds of '{expression}' should show whether a 10 chains"
        );
    }
}

#[test]
fn test_wrath_glory_mechanics() {
    // Test W&G success counting and wrath dice
    let result = parse_and_roll("wng 4d6").unwrap();
    assert_eq!(result.len(), 1);

    // Should have success counting
    assert!(result[0].successes.is_some());

    // Should have wrath die information
    assert!(result[0].wng_wrath_die.is_some() || result[0].wng_wrath_dice.is_some());

    // Test difficulty mechanics
    let result = parse_and_roll("wng dn3 4d6").unwrap();
    let has_difficulty_note = result[0]
        .notes
        .iter()
        .any(|note| note.contains("Difficulty 3"));
    assert!(has_difficulty_note, "Should have difficulty note");

    // Test multiple wrath dice
    let result = parse_and_roll("wng w2 4d6").unwrap();
    assert!(result[0].successes.is_some());
}

#[test]
fn test_marvel_multiverse_mechanics() {
    // Whatever the edges and troubles reroll, the total is the three final
    // dice with the Marvel logo (shown as -1) counted as 6, and the logo shows
    // exactly when the roll is Fantastic.
    let mut saw_fantastic = false;

    for expression in ["mm", "mm e", "mm t", "mm 2e", "mm 3t", "mm 2e 3t", "mm e t"] {
        for roll in roll_across_seeds(expression, 60) {
            let final_dice = &roll.dice_groups[1].rolls;
            let shows_m = final_dice[1] == -1;
            let sum: i32 = final_dice
                .iter()
                .map(|&d| if d == -1 { 6 } else { d })
                .sum();

            assert_eq!(roll.total, sum, "'{expression}' final dice {final_dice:?}");
            assert_eq!(
                roll.notes.iter().any(|n| n.contains("Fantastic")),
                shows_m,
                "'{expression}' final dice {final_dice:?}: {:?}",
                roll.notes
            );
            saw_fantastic |= shows_m;
        }
    }

    assert!(saw_fantastic, "the sweep should include a Fantastic roll");
}

#[test]
fn test_marvel_multiverse_edge_trouble_counts() {
    // A bare `mme`/`mmt` is one edge/trouble, as `mm e` is (it used to be none).
    // Edges and troubles cancel first; the 500 dice cap applies to what is left.
    // An overflow is rejected, never dropped or cancelled.
    // (expression, the edge/trouble note it must carry, or None to be rejected)
    let cases = vec![
        ("mm e", Some("1 edge")),
        ("3d6 mme", Some("1 edge")),
        ("3d6 mmt", Some("1 trouble")),
        ("mm 500e", Some("500 edges")),
        ("3d6 mmt500", Some("500 troubles")),
        ("mm 501e 500t", Some("1 edge")),
        ("mm 501e 1t", Some("500 edges")),
        ("mm 300e 800t", Some("500 troubles")),
        ("mm 1000e 499t", None), // 501 left after cancelling
        ("mm 501t", None),
        ("3d6 mme501", None),
        ("mm 99999999999e", None),              // once rolled 1 edge
        ("mm 99999999999e 99999999999t", None), // must not cancel to a plain roll
        ("3d6 mmt99999999999", None),           // once rolled 0 troubles
        ("3d6 mmex", None),
        // One Marvel modifier per roll: a second raw token used to be ignored
        ("3d6 mm mme2", None),
        ("3d6 mme2 mmt1", None),
        ("3d6 mme5 mme5", None),
    ];

    for (expression, note) in cases {
        match note {
            Some(note) => {
                let result = roll_one(expression, "Marvel edge/trouble count");
                assert!(
                    result.notes.iter().any(|n| n == note),
                    "'{expression}' should note '{note}': {:?}",
                    result.notes
                );
            }
            None => assert_invalid(expression),
        }
    }
}

#[test]
fn test_marvel_multiverse_rulebook_rerolls() {
    // Seeds chosen to land on each rule (Roll20 compendium, Edges and Troubles /
    // Fantastic Rolls): "An M is always considered to be the best die number";
    // a rerolled Marvel die can come up M; 6 M 6 "automatically succeeds.
    // Ignore any trouble at that point."
    // (expression, seed, total, a note it must carry, whether the M shows)
    let cases = vec![
        // Trouble rerolls the M, not the regular 6 beside it
        ("mm t", 3, 13, "Trouble 1: Rerolled M → 3", false),
        // The rerolled-away M no longer shows, and the roll is not Fantastic
        ("mm t", 7, 6, "Trouble 1: Rerolled M → 2", false),
        // An edge on the Marvel die can roll the logo: an M, worth 6
        ("mm e", 32, 15, "Edge 1: Rerolled 2 → M", true),
        // Ultimate Fantastic ignores trouble
        ("mm t", 22, 18, "trouble ignored", true),
        ("mm 2t", 22, 18, "trouble ignored", true),
    ];

    for (expression, seed, total, note, shows_m) in cases {
        let result = roll_at_seed(expression, seed);
        assert_eq!(result.total, total, "'{expression}' at seed {seed}");
        assert!(
            result.notes.iter().any(|n| n.contains(note)),
            "'{expression}' at seed {seed} should note '{note}': {:?}",
            result.notes
        );
        let final_dice = &result.dice_groups[1].rolls;
        assert_eq!(
            final_dice[1] == -1,
            shows_m,
            "'{expression}' at seed {seed}: M shown on {final_dice:?}"
        );
        assert_eq!(
            result.notes.iter().any(|n| n.contains("Fantastic")),
            shows_m,
            "'{expression}' at seed {seed}: Fantastic note should match the final die"
        );
    }
}

#[test]
fn test_marvel_multiverse_dice_operands() {
    // Dice math on a Marvel roll is rolled and shown, as numbers already were
    // applied; `mm + 1d6` used to drop the d6 without a word.
    // (expression, display group the operand dice must appear in)
    let cases = vec![
        ("mm + 1d6", "add"),
        ("mm 2e - 1d4", "subtract"),
        ("mm 3t * 1d2", "multiply"),
        ("3d6 mme2 / 1d2", "divide"),
    ];

    for (expression, group) in cases {
        let result = roll_one(expression, "Marvel with a dice operand");
        assert!(
            result.dice_groups.iter().any(|g| g.modifier_type == group),
            "'{expression}' should roll and show its operand dice"
        );
    }
}

#[test]
fn test_wrath_glory_modes_and_trailing_math() {
    // `!soak`, `!exempt` and `!dmg` count Icons with no Wrath Die (Core
    // Rulebook v2.1); they used to roll an ordinary test with one. Total mode
    // (`wngt`) keeps the user's math, which it used to drop.
    // (expression, use_total, wrath dice, pool size, comment kept)
    let cases = vec![
        ("wng 4d6 !soak", false, 0, 4, None),
        ("wng 5d6 !dmg", false, 0, 5, None),
        ("wng w2 4d6 !exempt", false, 0, 4, None),
        ("wng dn3 6d6 !soak", false, 0, 6, None),
        ("wng 4d6 ! SOAK hits", false, 0, 4, Some("SOAK hits")),
        // A comment that names no mode stays a comment on an ordinary test
        ("wng 4d6 !hi", false, 1, 4, Some("hi")),
        // Trailing math no longer turns the pool into an extra operand
    ];

    for (expression, use_total, wrath, pool, comment) in cases {
        let rolls = dicemaiden_rs::parser::parse_dice_string(expression)
            .unwrap_or_else(|e| panic!("'{expression}' should parse: {e}"));
        let roll = &rolls[0];
        assert_eq!(roll.count, pool, "'{expression}' pool size");
        assert!(
            roll.modifiers.iter().any(|m| matches!(
                m,
                Modifier::WrathGlory(_, total, w) if *total == use_total && *w == wrath
            )),
            "'{expression}' should be total={use_total} with {wrath} wrath dice: {:?}",
            roll.modifiers
        );
        assert_eq!(roll.comment.as_deref(), comment, "'{expression}' comment");
    }

    // Icon counts take no math (bonuses are pool dice); it used to be dropped
    for expression in ["wng 4d6 + 1", "wng w2 dn3 5d6 - 1", "wng 4d6 + 2 !soak"] {
        assert_invalid(expression);
    }

    // Total mode keeps the math: [1, 1, 1, 1] + 2
    assert_eq!(roll_one("4d1 wngt + 2", "W&G total with math").total, 6);
    assert_eq!(roll_one("4d1 wngw0t + 2", "W&G total, no wrath").total, 6);
}

#[test]
fn test_dark_heresy_trailing_math() {
    // `dh 4d10 + 2` fell back to bare `dh` with the 4d10 as an extra operand:
    // 5 dice and no explosion on the pool. It now keeps the pool and its ie10.
    // (expression, pool size, the math modifier it must carry)
    let cases = vec![
        ("dh 4d10 + 2", 4, "Add(2)"),
        ("dh 2d10 - 1", 2, "Subtract(1)"),
        ("dh 2d10+1", 2, "Add(1)"),
        ("dh 3d10 * 2", 3, "Multiply(2)"),
    ];

    for (expression, pool, math) in cases {
        let rolls = dicemaiden_rs::parser::parse_dice_string(expression)
            .unwrap_or_else(|e| panic!("'{expression}' should parse: {e}"));
        let roll = &rolls[0];
        let modifiers: Vec<String> = roll.modifiers.iter().map(|m| format!("{m:?}")).collect();
        assert_eq!((roll.count, roll.sides), (pool, 10), "'{expression}' pool");
        assert!(
            ["ExplodeIndefinite(Some(10))", "DarkHeresy", math]
                .iter()
                .all(|wanted| modifiers.iter().any(|m| m == wanted)),
            "'{expression}' should explode, be Dark Heresy and apply {math}: {modifiers:?}"
        );
    }
}

#[test]
fn test_cypher_total_and_special_rolls() {
    // Cypher System Reference Document: a bonus counts toward the target; a
    // natural 19/20 is a minor/major effect only on a success; a natural 17/18
    // is +1/+2 damage in combat with no effect. Seeds land on each natural.
    // (expression, seed, natural, the verdict note, the special note or "")
    let cases = vec![
        ("cs 3 + 2", 18, 7, "**SUCCESS** (rolled 9 vs target 9)", ""),
        (
            "cs 3",
            0,
            17,
            "**SUCCESS**",
            "+1 damage if this is an attack",
        ),
        (
            "cs 3",
            16,
            19,
            "**SUCCESS**",
            "**MINOR EFFECT** (Natural 19)",
        ),
        ("cs 7", 16, 19, "**FAILURE**", ""),
    ];
    for (expression, seed, natural, verdict, special) in cases {
        let result = roll_at_seed(expression, seed);
        assert_eq!(
            result.individual_rolls[0], natural,
            "'{expression}' seed {seed}"
        );
        assert!(
            result.notes.iter().any(|n| n.contains(verdict)),
            "'{expression}' seed {seed}: {:?}",
            result.notes
        );
        let has_effect = result
            .notes
            .iter()
            .any(|n| n.contains("EFFECT") || n.contains("damage"));
        if special.is_empty() {
            assert!(
                !has_effect,
                "'{expression}' seed {seed}: {:?}",
                result.notes
            );
        } else {
            assert!(
                result.notes.iter().any(|n| n.contains(special)),
                "'{expression}' seed {seed}: {:?}",
                result.notes
            );
        }
    }
}

#[test]
fn test_mothership_skill_bonus_and_00_99() {
    // Player's Survival Guide §5: a Skill adds its bonus to the Stat you roll
    // under. §4.1: "A roll of 00 is always a Critical Hit and a roll of 99 is
    // always a Critical Failure" (00 is rolled as 100).
    let folds = vec![
        ("ms45 + 10", "1d100 ms55"),
        ("ms45 + 10 + 5", "1d100 ms60"), // bonuses stack (Tactics, Command)
        ("ms45 - 10", "1d100 ms35"),
        ("+ms45 + 10", "2d100 ms55a"),
        ("-ms45 + 15", "2d100 ms60d"),
        ("ms95 + 20", "1d100 ms115"),
        ("ms + 10", "1d100 ms60"), // on the default target of 50
        ("+ms + 3", "2d100 ms53a"),
    ];
    for (alias, expansion) in folds {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expansion.to_string()),
            "'{alias}'"
        );
    }

    // (expression, seed, roll, succeeds)
    let edges = vec![
        ("ms1", 0, 100, true),
        ("ms99", 0, 100, true),
        ("ms99", 0, 99, false),
        ("ms95 + 20", 0, 99, false),
    ];
    for (expression, _, roll, succeeds) in edges {
        let seed = (0..20000u64)
            .find(|&seed| roll_at_seed(expression, seed).kept_rolls[0] == roll)
            .unwrap_or_else(|| panic!("no seed rolls {roll} for '{expression}'"));
        let result = roll_at_seed(expression, seed);
        assert_eq!(
            result.successes.is_some(),
            succeeds,
            "'{expression}' rolling {roll}: {:?}",
            result.notes
        );
        let critical = if succeeds {
            "CRITICAL SUCCESS"
        } else {
            "CRITICAL FAILURE"
        };
        assert!(
            result.notes.iter().any(|n| n.contains(critical)),
            "'{expression}' rolling {roll}: {:?}",
            result.notes
        );
    }
}

#[test]
fn test_no_math_on_dice_count_systems() {
    // These read Icons, sixes or the highest die and apply no math. Added dice
    // join the pool and work; a number or `- * /` is refused, naming dice to
    // add instead. (expression, refused?, hint in the error)
    let cases = vec![
        ("fitd3 + 1", true, "`+ 1d6`"),
        // Zero dice can't take added dice either: the pool is `fitd1`
        ("fitd0 + 1", true, "Write `fitd1`"),
        ("fitd0 + 2d6", true, "Write `fitd2`"),
        ("fitd0 + 1 + 1d6", true, "Write `fitd2`"),
        ("fitd0 + 11", true, "like `fitd1`"),
        ("fitd0 + 1d8", true, "like `fitd1`"),
        ("fitd0 - 1", true, "like `fitd1`"),
        ("ww4 + 1", true, "`+ 1d6`"),
        ("ww4c1 + 2", true, "`+ 2d6`"),
        ("2lf4 + 1", true, "`+ 1d6`"),
        ("wng 4d6 + 3", true, "`+ 3d6`"),
        ("fitd2 + 1d6", false, ""),
        ("ww4 + 1d6", false, ""),
        ("2lf4 + 1d6", false, ""),
        ("wng 4d6 + 1d6", false, ""),
        ("wng 4d6 k3", true, "write only dice, like `wng 4d6`"),
    ];
    for (expression, refused, hint) in cases {
        match parse_and_roll(expression) {
            Err(e) if refused => assert!(e.to_string().contains(hint), "'{expression}': {e}"),
            Ok(_) if !refused => {}
            other => panic!(
                "'{expression}' refused={refused}: {:?}",
                other.map(|r| r.len())
            ),
        }
    }
}

#[test]
fn test_fudge_dice_mechanics() {
    // A fudge die is a d3 read as -, blank, +, so the total is the pluses
    // minus the minuses.
    for roll in roll_across_seeds("4df", 40) {
        let expected: Vec<&str> = roll
            .individual_rolls
            .iter()
            .map(|&die| match die {
                1 => "-",
                2 => " ",
                3 => "+",
                other => panic!("a fudge die rolled {other}"),
            })
            .collect();
        let symbols = roll.fudge_symbols.as_ref().expect("fudge symbols");
        assert_eq!(symbols, &expected, "4df rolled {:?}", roll.individual_rolls);

        let count = |face: i32| roll.individual_rolls.iter().filter(|&&d| d == face).count() as i32;
        assert_eq!(roll.total, count(3) - count(1), "4df symbols {symbols:?}");
    }
}

#[test]
fn test_godbound_damage_mechanics() {
    // `gb` reads the d20 off the damage chart (1-=0, 2-5=1, 6-9=2, 10+=4);
    // `gbs` is straight damage, the roll itself.
    let chart = |roll: i32| match roll {
        ..=1 => 0,
        2..=5 => 1,
        6..=9 => 2,
        _ => 4,
    };
    let mut chart_results = std::collections::BTreeSet::new();

    for roll in roll_across_seeds("gb", 200) {
        let damage = chart(roll.total);
        assert_eq!(
            roll.godbound_damage,
            Some(damage),
            "gb rolled {}",
            roll.total
        );
        assert!(
            roll.notes
                .contains(&format!("Damage chart: {} → {damage}", roll.total)),
            "gb rolled {}: {:?}",
            roll.total,
            roll.notes
        );
        chart_results.insert(damage);
    }
    assert_eq!(
        chart_results.into_iter().collect::<Vec<_>>(),
        vec![0, 1, 2, 4],
        "the sweep should reach every row of the chart"
    );

    for roll in roll_across_seeds("gbs", 40) {
        assert_eq!(roll.godbound_damage, Some(roll.total), "{:?}", roll.notes);
        assert!(
            roll.notes
                .iter()
                .any(|note| note.contains("Straight damage")),
            "gbs should note straight damage: {:?}",
            roll.notes
        );
    }
}

// ============================================================================
// SYSTEM EDGE CASES
// ============================================================================

#[test]
fn test_system_roll_sets() {
    // Test game systems work with roll sets
    let roll_set_systems = vec![
        "3 sw8", "3 cpr", "3 wit", "3 4cod", "3 gb", "3 mm", "3 cs 5", "3 vtm5h2", "3 2lf4l",
        "3 2lf4f", "3 1lf5",
    ];
    for system in roll_set_systems {
        let result = parse_and_roll(system);
        assert!(result.is_ok(), "Roll set '{}' should work", system);

        let results = result.unwrap();
        assert_eq!(results.len(), 3, "Should have 3 sets for '{}'", system);

        for roll in &results {
            assert!(roll.label.as_ref().unwrap().starts_with("Set "));
        }
    }
}

#[test]
fn test_dnd_aliases_comprehensive() {
    // Test D&D/Pathfinder aliases mentioned in roll_syntax.md
    let dnd_aliases = vec![
        // Basic aliases
        ("attack", "1d20", "Basic attack roll"),
        ("skill", "1d20", "Basic skill check"),
        ("save", "1d20", "Basic saving throw"),
        // Aliases with modifiers
        ("attack +5", "1d20 + 5", "Attack with bonus"),
        ("attack -2", "1d20 - 2", "Attack with penalty"),
        ("skill +3", "1d20 + 3", "Skill with bonus"),
        ("skill -4", "1d20 - 4", "Skill with penalty"),
        ("save +2", "1d20 + 2", "Save with bonus"),
        ("save -1", "1d20 - 1", "Save with penalty"),
        // Large modifiers
        ("attack +10", "1d20 + 10", "High-level attack"),
        ("skill -5", "1d20 - 5", "Difficult skill check"),
        ("save +8", "1d20 + 8", "High save bonus"),
    ];

    for (alias, expected_equivalent, description) in dnd_aliases {
        // Test that the alias works
        let alias_result = parse_and_roll(alias);
        assert!(
            alias_result.is_ok(),
            "D&D alias '{}' should parse: {}",
            alias,
            description
        );

        // Test that the equivalent expression also works
        let equivalent_result = parse_and_roll(expected_equivalent);
        assert!(
            equivalent_result.is_ok(),
            "Equivalent '{}' should parse: {}",
            expected_equivalent,
            description
        );

        let alias_roll = alias_result.unwrap();
        let equiv_roll = equivalent_result.unwrap();

        // Both should produce results in similar ranges (can't test exact equality due to randomness)
        assert_eq!(
            alias_roll[0].individual_rolls.len(),
            equiv_roll[0].individual_rolls.len(),
            "Dice count should match for '{}' vs '{}': {}",
            alias,
            expected_equivalent,
            description
        );
    }

    // Test D&D advantage/disadvantage in different contexts
    let advantage_tests = vec![
        ("+d20", "Advantage"),
        ("-d20", "Disadvantage"),
        ("+d20 + 5", "Advantage with modifier"),
        ("-d20 - 2", "Disadvantage with penalty"),
        ("3 +d20", "Advantage roll sets"),
        ("2 -d20 + 3", "Disadvantage roll sets with modifier"),
    ];

    for (expression, description) in advantage_tests {
        let result = parse_and_roll(expression);
        assert!(
            result.is_ok(),
            "Advantage test '{}' should work: {}",
            expression,
            description
        );

        let results = result.unwrap();
        if expression.contains("3 ") || expression.contains("2 ") {
            // Roll sets
            assert!(
                results.len() >= 2,
                "Should have multiple sets for '{}'",
                expression
            );
        } else {
            // Single roll
            assert_eq!(
                results.len(),
                1,
                "Should have single result for '{}'",
                expression
            );
        }
    }
}

#[test]
fn test_hero_killing_stun_multiplier_is_fifth_edition() {
    // 5th Edition rolls 1d6-1 for the STUN Multiplier with a minimum of 1, so
    // the multiplier spans 1 through 5. The 1d3 multiplier capped at 3 belongs
    // to 6th Edition and understates high-end killing damage badly.
    let mut multipliers_seen = std::collections::BTreeSet::new();

    for result in roll_across_seeds("3hsk", 300) {
        // "Killing damage: 12 BODY, 36 STUN (×3)"
        let (_, multiplier) = note_with_number(&result, "Killing damage", "(×", ")")
            .unwrap_or_else(|| panic!("a killing roll should report its multiplier"));

        multipliers_seen.insert(multiplier);
    }

    assert_eq!(
        multipliers_seen,
        [1, 2, 3, 4, 5].into_iter().collect(),
        "the 5e STUN Multiplier is 1d6-1, minimum 1"
    );
}

#[test]
fn test_hero_killing_stun_overflow_is_an_error() {
    // STUN = BODY x the multiplier. With BODY near i32::MIN, a multiplier of 1
    // fits and any higher one used to wrap to a nonsense total in release
    // builds. Seeded, not in the corpus: whether it overflows depends on the
    // multiplier roll, which would make outcomes.snap vary between runs.
    let expression = "3hsk * 999 - 2147483647";
    let mut overflowed = 0;
    for seed in 0..50 {
        if let Err(e) = parse_and_roll_with_rng(expression, &mut create_seeded_rng(seed)) {
            assert_eq!(
                e.to_string(),
                "The total is too big to show",
                "'{expression}' seed {seed}"
            );
            overflowed += 1;
        }
    }
    assert!(
        overflowed > 0,
        "a multiplier above 1 should overflow '{expression}'"
    );
}

#[test]
fn test_hero_system_variants() {
    // Test Hero System variants mentioned in roll_syntax.md but not currently tested
    let hero_variants = vec![
        // Fractional dice
        ("2.5hsk", "2½d6 killing damage"),
        ("1.5hsn", "1½d6 normal damage"),
        ("3.5hsk", "3½d6 killing damage"),
        // Single-die versions
        ("hsn", "Single die normal damage"),
        ("hsk", "Single die killing damage"),
        ("hsh", "Single die to-hit"),
        // Additional fractional notation
        ("1hsk1", "1d6 + 1d3 killing (fractional notation)"),
        ("2hsk1", "2d6 + 1d3 killing (fractional notation)"),
        ("3hsn1", "3d6 + 1d3 normal (if supported)"),
    ];

    for (expression, description) in hero_variants {
        let result = parse_and_roll(expression);
        assert!(
            result.is_ok(),
            "Hero System variant '{}' should parse: {}",
            expression,
            description
        );

        let results = result.unwrap();
        assert!(
            !results.is_empty(),
            "Should have results for '{}': {}",
            expression,
            description
        );

        // Basic validation - should have reasonable totals
        assert!(
            results[0].total >= 0,
            "Should have non-negative total for '{}': {}",
            expression,
            description
        );

        // Check if it has the Hero System notes
        let has_hero_note = results[0].notes.iter().any(|note| {
            note.contains("Hero")
                || note.contains("damage")
                || note.contains("hit")
                || note.contains("Hits on")
                || note.contains("BODY")
                || note.contains("STUN")
        });
        assert!(
            has_hero_note,
            "Should have Hero System notes for '{}': {}",
            expression, description
        );
    }

    // Test Hero System with modifiers
    let hero_modifier_tests = vec!["2hsn + 5", "3hsk - 2", "hsh + 3", "2.5hsk * 2", "1hsk1 + 4"];

    for test in hero_modifier_tests {
        let result = parse_and_roll(test);
        assert!(
            result.is_ok(),
            "Hero System modifier test '{}' should parse",
            test
        );
    }
}

#[test]
fn test_silhouette_variants() {
    // Test Silhouette System variants mentioned in roll_syntax.md
    let silhouette_variants = vec![
        ("sil", 1, "Default Silhouette (1 die)"),
        ("sil1", 1, "Silhouette 1 die explicitly"),
        ("sil3", 3, "Silhouette 3 dice"),
        ("sil5", 5, "Silhouette 5 dice"),
        ("sil10", 10, "Silhouette 10 dice (maximum)"),
    ];

    for (expression, expected_dice, description) in silhouette_variants {
        let result = parse_and_roll(expression);
        assert!(
            result.is_ok(),
            "Silhouette variant '{}' should parse: {}",
            expression,
            description
        );

        let results = result.unwrap();
        assert!(
            !results.is_empty(),
            "Should have results for '{}': {}",
            expression,
            description
        );

        // Check that the correct number of dice were rolled
        assert_eq!(
            results[0].individual_rolls.len(),
            expected_dice,
            "Should have {} dice for '{}': {}",
            expected_dice,
            expression,
            description
        );

        // Silhouette system should keep highest + bonus for extra 6s
        // Total should be at least 1 (minimum die result)
        assert!(
            results[0].total >= 1,
            "Should have positive total for '{}': {}",
            expression,
            description
        );

        // Should be reasonable maximum (6 + extra 6s)
        assert!(
            results[0].total <= 6 + expected_dice as i32,
            "Total should be reasonable for '{}': {}",
            expression,
            description
        );
    }

    // Test invalid Silhouette dice counts
    let invalid_silhouette = vec![
        "sil0",  // Zero dice
        "sil11", // Too many dice
        "sil20", // Way too many dice
    ];

    for invalid_test in invalid_silhouette {
        let result = parse_and_roll(invalid_test);
        assert!(
            result.is_err(),
            "Invalid Silhouette '{}' should fail",
            invalid_test
        );
    }

    // Test Silhouette with modifiers
    let silhouette_modifier_tests = vec!["sil3 + 2", "sil5 - 1", "sil + 3", "sil10 * 2"];

    for test in silhouette_modifier_tests {
        let result = parse_and_roll(test);
        assert!(
            result.is_ok(),
            "Silhouette modifier test '{}' should parse",
            test
        );
    }
}

#[test]
fn test_conan_system_variants() {
    // Test Conan system variants mentioned in roll_syntax.md
    let conan_variants = vec![
        // Skill dice variants
        ("conan", "Default 2d20 skill"),
        ("conan1", "1d20 skill"),
        ("conan3", "3d20 skill"),
        ("conan4", "4d20 skill"),
        ("conan5", "5d20 skill"),
        ("conan9", "5d20 plus the +4d20 assistance dice allow"),
        // Skill tests against a target number
        ("conan tn12", "Target number only"),
        ("conan tn12f3", "Target number and Focus"),
        ("conan tn12f3c19", "Untrained: complications on 19-20"),
        ("conan4 tn14f5", "Momentum-bought dice with a target number"),
        ("conan2tn12f3", "Packed single-token form"),
        ("conantn12", "Packed form defaulting to 2d20"),
        // Combat dice variants
        ("cd", "Default 1d6 combat"),
        ("cd4", "4d6 combat"),
        ("cd10", "10d6 combat"),
        // Combined attacks
        ("conan3cd5", "3d20 skill + 5d6 combat"),
        ("conan2cd4", "2d20 skill + 4d6 combat"),
        ("conan4cd6", "4d20 skill + 6d6 combat"),
    ];

    for (expression, description) in conan_variants {
        let result = parse_and_roll(expression);
        assert!(
            result.is_ok(),
            "Conan variant '{}' should parse: {}",
            expression,
            description
        );

        let results = result.unwrap();
        assert!(
            !results.is_empty(),
            "Should have results for '{}': {}",
            expression,
            description
        );

        // Check for appropriate notes or mechanics
        let has_conan_note = results[0]
            .notes
            .iter()
            .any(|note| note.contains("Combat dice") || note.contains("effect"));

        if expression.starts_with("cd") || expression.contains("cd") {
            assert!(
                has_conan_note,
                "Combat dice should have interpretation notes for '{}': {}",
                expression, description
            );
        }

        // Should have reasonable totals
        assert!(
            results[0].total >= 0,
            "Should have non-negative total for '{}': {}",
            expression,
            description
        );
    }

    // Test Conan with modifiers
    let conan_modifier_tests = vec!["cd4 + 3", "conan2cd4 + 5"];

    for test in conan_modifier_tests {
        let result = parse_and_roll(test);
        assert!(
            result.is_ok(),
            "Conan modifier test '{}' should parse",
            test
        );
    }

    // Test invalid Conan variants
    let invalid_conan = vec![
        "conan10",       // More dice than 5d20 plus 4 assistance dice
        "cd0",           // Zero combat dice
        "conan tn0",     // Target number below the d20 range
        "conan tn21",    // Target number above the d20 range
        "conan tn12f6",  // Focus above the maximum rating of 5
        "conan tn3f5",   // Focus cannot exceed the target number
        "conan tn12c1",  // Every die would complicate
        "conan tn12c21", // No die can ever complicate
    ];

    for invalid_test in invalid_conan {
        let result = parse_and_roll(invalid_test);
        assert!(
            result.is_err(),
            "Invalid Conan '{}' should fail",
            invalid_test
        );
    }
}

#[test]
fn test_conan_skill_test_successes() {
    // A d1 pool fixes every face at 1, so these counts cannot vary with the dice.
    let success_cases = vec![
        (
            "2d1 tn1",
            2,
            "each die at or under the target scores one success",
        ),
        ("4d1 tn1", 4, "one success per die, across a larger pool"),
        (
            "2d1 tn20",
            2,
            "a high target number still scores one per die",
        ),
        (
            "2d1 tn1f1",
            4,
            "a die at or under the Focus scores two instead",
        ),
        (
            "5d1 tn5f5",
            10,
            "Focus at its maximum rating doubles every die",
        ),
    ];

    for (expression, expected, description) in success_cases {
        let result = roll_one(expression, description);
        assert_eq!(
            result.successes,
            Some(expected),
            "'{expression}' should score {expected} successes: {description}"
        );
    }

    // Proves `tn12f3` is consumed as one token: were the `f3` split off as the
    // failure modifier it would subtract from the successes instead of doubling.
    let result = roll_one("2d1 tn1f1", "f inside tn is not the failure modifier");
    assert_eq!(result.failures, None, "tn must not leave a failure count");
}

#[test]
fn test_conan_complications() {
    // Seed 99991 rolls [19, 19] and seed 1 rolls [17, 20], which fixes what does
    // and does not complicate without fixing the dice notation.
    let complication_cases = vec![
        (
            "conan tn12",
            99991,
            None,
            "trained: a 19 is not a complication",
        ),
        (
            "conan tn12c19",
            99991,
            Some("2 complications"),
            "untrained: 19-20 complicates, once per die",
        ),
        (
            "conan tn12",
            1,
            Some("1 complication"),
            "a 20 complicates on an ordinary test",
        ),
    ];

    for (expression, seed, expected_note, description) in complication_cases {
        let mut results = parse_and_roll_with_rng(expression, &mut create_seeded_rng(seed))
            .unwrap_or_else(|e| panic!("'{expression}' should roll: {description} - {e}"));
        let result = results.remove(0);
        let note = result
            .notes
            .iter()
            .find(|note| note.contains("complication"))
            .map(String::as_str);

        assert_eq!(
            note, expected_note,
            "'{expression}' at seed {seed}: {description}"
        );
    }

    // A Complication never turns a success into a failure: at seed 1 the 20 is
    // at or under a target number of 20, so it scores and complicates at once.
    let mut results = parse_and_roll_with_rng("conan tn20", &mut create_seeded_rng(1))
        .expect("a maximum target number should roll");
    let result = results.remove(0);
    assert_eq!(
        result.successes,
        Some(2),
        "both dice are at or under a target number of 20"
    );
    assert!(
        result.notes.iter().any(|note| note == "1 complication"),
        "the 20 should still complicate: {:?}",
        result.notes
    );
}

#[test]
fn test_conan_without_target_number_counts_nothing() {
    // Without a target number this is the rulebook's basic skill test and nothing
    // more: the faces, with no success count and no sum of d20s invented for a
    // system that has no use for one.
    for expression in ["conan", "conan3", "conan9"] {
        let result = roll_one(expression, "bare skill roll");
        assert_eq!(
            result.successes, None,
            "'{expression}' must not report successes without a target number"
        );
        assert!(
            result.no_results,
            "'{expression}' must not show a total for a plain skill test"
        );
        assert!(
            result.notes.is_empty(),
            "'{expression}' should add no notes: {:?}",
            result.notes
        );
    }

    // Math has nothing to apply to: there is no sum of d20s. It is refused,
    // not added to a total the rules never read.
    assert_invalid("conan + 2");
}

#[test]
fn test_conan_combat_dice_are_damage_not_successes() {
    // Combat dice deal damage. Damage must never be added to, or reported as,
    // the success count of the d20s it accompanies. A combat die deals
    // 1=1, 2=2, 3-4=0, 5-6=1.
    let damage = |dice: &[i32]| -> i32 {
        dice.iter()
            .map(|&die| match die {
                1 | 5 | 6 => 1,
                2 => 2,
                _ => 0,
            })
            .sum()
    };

    for result in roll_across_seeds("conan2cd4 tn12", 40) {
        let d20s = &result.dice_groups[0].rolls;
        let combat_dice = &result.dice_groups[1].rolls;
        assert_eq!(
            result.successes,
            Some(d20s.iter().filter(|&&d| d <= 12).count() as i32),
            "successes must come from the d20s {d20s:?} alone"
        );

        let expected = damage(combat_dice).to_string();
        assert!(
            result
                .notes
                .iter()
                .any(|note| note.split_once(" damage").map(|(n, _)| n) == Some(&*expected)),
            "{combat_dice:?} should be reported as {expected} damage: {:?}",
            result.notes
        );
    }

    for standalone in roll_across_seeds("cd4", 40) {
        assert_eq!(
            standalone.successes, None,
            "combat dice alone are damage, not successes"
        );
        assert_eq!(
            standalone.total,
            damage(&standalone.individual_rolls),
            "cd4 rolled {:?}",
            standalone.individual_rolls
        );
    }
}

#[test]
fn test_complex_system_combinations() {
    // Test complex system combinations mentioned in roll_syntax.md
    let complex_combinations = vec![
        // Godbound with complex modifiers
        ("gbs 2d10 + 5", "Godbound straight 2d10 with bonus"),
        ("gb 3d8 - 2", "Godbound 3d8 with penalty"),
        ("gbs 1d20 * 2", "Godbound straight with multiplier"),
        // Brave New World with modifiers
        ("bnw4 + 2", "BNW 4-die pool with modifier"),
        ("bnw5 - 1", "BNW 5-die pool with penalty"),
        ("bnw3 * 2", "BNW 3-die pool with multiplier"),
        // Complex Cypher System tests
        ("cs 1 + 5", "Cypher level 1 with modifier"),
        ("cs 10 - 3", "Cypher level 10 with penalty"),
    ];

    for (expression, description) in complex_combinations {
        let result = parse_and_roll(expression);
        assert!(
            result.is_ok(),
            "Complex combination '{}' should parse: {}",
            expression,
            description
        );

        let results = result.unwrap();
        assert!(
            !results.is_empty(),
            "Should have results for '{}': {}",
            expression,
            description
        );

        // Verify appropriate mechanics are working
        match expression {
            expr if expr.contains("gb") => {
                assert!(
                    results[0].godbound_damage.is_some(),
                    "Godbound should have damage calculation for '{}'",
                    expr
                );
            }
            expr if expr.contains("cs") => {
                // Cypher system should have appropriate notes
                let has_cypher_note = results[0].notes.iter().any(|note| note.contains("Cypher"));
                assert!(
                    has_cypher_note,
                    "Cypher should have system notes for '{}'",
                    expr
                );
            }
            _ => {}
        }
    }
}

#[test]
fn test_success_pools_score_every_die() {
    // Each die at or above the target is a success, and a die showing the
    // double-success face scores a second one. An exploding die adds one more
    // die per explosion face rolled, and that die scores and explodes too.
    // (expression, base dice, target, explodes on, scores double on)
    let pools = vec![
        // Storypath: Xd10 t8 ie10
        ("sp1", 1, 8, Some(10), None),
        ("sp3", 3, 8, Some(10), None),
        ("sp12", 12, 8, Some(10), None),
        ("sp15", 15, 8, Some(10), None),
        ("sp4t7", 4, 7, Some(10), None),
        ("sp3t6", 3, 6, Some(10), None),
        ("sp5t9", 5, 9, Some(10), None),
        // Sunsails New Millennium: Xd6 ie6 t4
        ("snm1", 1, 4, Some(6), None),
        ("snm3", 3, 4, Some(6), None),
        ("snm10", 10, 4, Some(6), None),
        ("snm12", 12, 4, Some(6), None),
        // Year Zero: Xd6 t6
        ("1yz", 1, 6, None, None),
        ("6yz", 6, 6, None, None),
        ("15yz", 15, 6, None, None),
        // Warhammer 40k / Age of Sigmar: XdY+ is Xd6 tY
        ("1wh2+", 1, 2, None, None),
        ("2wh3+", 2, 3, None, None),
        ("6wh6+", 6, 6, None, None),
        ("10wh4+", 10, 4, None, None),
        ("12wh2+", 12, 2, None, None),
        ("3wh1+", 3, 1, None, None),
        // Exalted: Xd10 t7 t10, or a custom target with exXtY
        ("ex1", 1, 7, None, Some(10)),
        ("ex5", 5, 7, None, Some(10)),
        ("ex15", 15, 7, None, Some(10)),
        ("ex5t8", 5, 8, None, Some(10)),
        ("ex3t6", 3, 6, None, Some(10)),
        ("ex6t9", 6, 9, None, Some(10)),
        ("ex12t5", 12, 5, None, Some(10)),
        ("ex1t10", 1, 10, None, Some(10)),
        ("ex20t4", 20, 4, None, Some(10)),
    ];
    let (mut saw_explosion, mut saw_double) = (false, false);

    for (expression, base_dice, target, explodes_on, doubles_on) in pools {
        for roll in roll_across_seeds(expression, 30) {
            let dice = &roll.individual_rolls;
            let showing = |face: Option<i32>| {
                face.map_or(0, |face| dice.iter().filter(|&&d| d == face).count())
            };

            let explosions = showing(explodes_on);
            assert_eq!(
                dice.len(),
                base_dice + explosions,
                "'{expression}' should roll {base_dice} dice plus one per explosion: {dice:?}"
            );

            let hits = dice.iter().filter(|&&d| d >= target).count();
            let doubles = showing(doubles_on);
            assert_eq!(
                roll.successes,
                Some((hits + doubles) as i32),
                "'{expression}' scored {dice:?} against {target}+"
            );

            saw_explosion |= explosions > 0;
            saw_double |= doubles > 0;
        }
    }

    assert!(saw_explosion, "the sweep should include an explosion");
    assert!(saw_double, "the sweep should include a double success");
}

#[test]
fn test_reroll_exact_face_touches_only_that_face() {
    // Exalted charms reroll one face (6s) "until it fails to appear": the new
    // value replaces the die, so a 7+ then scores. The first ten draws are the
    // dice themselves, so at the same seed an unsorted roll with and without
    // the reroll agree on every die that did not show the face. `rx` rerolls
    // each die showing the face exactly once; `irx` at least once.
    let cases = vec![
        // (expression, face, rerolls until the face is gone)
        ("ul 10d10 rx6", 6, false),
        ("ul 10d10 irx6", 6, true),
        ("ul 10d10 irx1", 1, true),
        ("ul 10d10 irx10", 10, true),
    ];
    let mut saw_reroll = false;

    for (expression, face, indefinite) in cases {
        for seed in 0..50 {
            let before = roll_at_seed("ul 10d10", seed).individual_rolls;
            let result = roll_at_seed(expression, seed);
            let after = &result.individual_rolls;
            assert_eq!(after.len(), before.len(), "'{expression}' seed {seed}");

            let showing = before.iter().filter(|&&d| d == face).count() as i32;
            let rerolls = note_with_number(&result, "rerolled", "", " d").map_or(0, |(_, n)| n);
            if indefinite {
                assert!(
                    rerolls >= showing,
                    "'{expression}' seed {seed}: {rerolls} rerolls"
                );
            } else {
                assert_eq!(
                    rerolls, showing,
                    "'{expression}' seed {seed}: one reroll per {face}"
                );
            }

            for (&old, &new) in before.iter().zip(after) {
                if old != face {
                    assert_eq!(new, old, "'{expression}' seed {seed} rerolled a {old}");
                }
                if indefinite {
                    assert_ne!(new, face, "'{expression}' seed {seed} left a {face}");
                }
                saw_reroll |= old == face;
            }
        }
    }

    assert!(saw_reroll, "the sweep should include a reroll");
}

#[test]
fn test_double_digit_dice() {
    // ddXY is 1dX * 10 + 1dY: the first die gives the tens and the second the
    // ones, and every face of each comes up.
    for (alias, tens_sides, ones_sides) in [
        ("dd23", 2, 3),
        ("dd34", 3, 4),
        ("dd66", 6, 6),
        ("dd88", 8, 8),
    ] {
        let mut tens_seen = std::collections::BTreeSet::new();
        let mut ones_seen = std::collections::BTreeSet::new();

        for roll in roll_across_seeds(alias, 100) {
            let tens = roll.dice_groups[0].rolls[0];
            let ones = roll.dice_groups[1].rolls[0];
            assert_eq!(
                roll.total,
                tens * 10 + ones,
                "'{alias}' rolled {tens} and {ones}"
            );
            assert!(roll.successes.is_none(), "'{alias}' is a total, not a pool");
            tens_seen.insert(tens);
            ones_seen.insert(ones);
        }

        assert_eq!(
            tens_seen.into_iter().collect::<Vec<_>>(),
            (1..=tens_sides).collect::<Vec<_>>(),
            "'{alias}' tens die faces"
        );
        assert_eq!(
            ones_seen.into_iter().collect::<Vec<_>>(),
            (1..=ones_sides).collect::<Vec<_>>(),
            "'{alias}' ones die faces"
        );
    }
}

#[test]
fn test_missing_systems_with_roll_sets() {
    // Test all missing systems work with roll sets
    let roll_set_tests = vec![
        ("3 sp4", "Storypath roll sets"),
        ("2 dd34", "Double digit roll sets"),
        ("4 snm5", "SNM roll sets"),
        ("3 6yz", "Year Zero roll sets"),
        ("2 3wh4+", "Warhammer roll sets"),
        ("3 5d6l", "D6 Legends roll sets"),
    ];

    for (expression, description) in roll_set_tests {
        assert_labelled_roll_sets(expression, description);
    }
}

#[test]
fn test_missing_systems_alias_expansion() {
    // Verify that alias expansion works correctly for missing systems
    let alias_expansion_tests = vec![
        // (alias, expected_expansion)
        ("sp4", "4d10 t8 ie10"),
        ("dd34", "1d3 * 10 + 1d4"),
        ("snm5", "5d6 ie6 t4"),
        ("6yz", "6d6 t6"),
        ("3wh4+", "3d6 t4"),
    ];

    for (alias, expected_expansion) in alias_expansion_tests {
        assert_alias_matches_expansion(alias, expected_expansion);
    }
}

#[test]
fn test_exalted_alias_expansion() {
    // Test that Exalted aliases expand correctly
    let exalted_alias_tests = vec![
        // (alias, expected_expansion)
        ("ex5", "5d10 t7 t10"),
        ("ex5t8", "5d10 t8 t10"),
        ("ex10", "10d10 t7 t10"),
        ("ex3t6", "3d10 t6 t10"),
    ];

    for (alias, expected_expansion) in exalted_alias_tests {
        assert_alias_matches_expansion(alias, expected_expansion);
    }
}

#[test]
fn test_exalted_with_roll_sets() {
    // Test Exalted system works with roll sets
    let exalted_roll_set_tests = vec![
        ("3 ex5", "Exalted roll sets"),
        ("2 ex8t6", "Exalted with custom target roll sets"),
        ("4 ex3", "Multiple small Exalted pools"),
    ];

    for (expression, description) in exalted_roll_set_tests {
        for roll in assert_labelled_roll_sets(expression, description) {
            assert!(
                roll.successes.is_some(),
                "Each Exalted set should have success counting"
            );
        }
    }
}

#[test]
fn test_wrath_glory_special_modes_comprehensive() {
    // !soak (Determination), !exempt and !dmg count Icons with no Wrath Die,
    // per the Core Rulebook v2.1 (pp.162, 183, 196), whatever `w#` says.
    let wng_special_modes = vec![
        ("wng 4d6 !soak", "Basic soak test"),
        ("wng w2 5d6 !soak", "Soak ignores a wrath count"),
        (
            "wng w1 dn6 4d6 !soak",
            "Soak ignores a wrath count and difficulty",
        ),
        ("wng dn3 4d6 !soak", "Soak with difficulty"),
        ("wng 6d6 !exempt", "Basic exempt test"),
        ("wng dn2 4d6 !exempt", "Exempt with difficulty"),
        ("wng w3 dn1 5d6 !exempt", "Exempt ignores a wrath count"),
        ("wng 5d6 !dmg", "Basic damage test"),
        ("wng w2 6d6 !dmg", "Damage ignores a wrath count"),
        ("wng w5 6d6 !dmg", "Damage ignores the largest wrath count"),
    ];

    for (expression, description) in wng_special_modes {
        let roll = roll_one(expression, description);
        assert!(
            roll.successes.is_some() && roll.wng_icons.is_some(),
            "'{expression}' should count Icons: {description}"
        );
        assert!(
            roll.wng_wrath_dice.is_none()
                && roll.wng_wrath_die.is_none()
                && !roll.notes.iter().any(|n| n.contains("Wrath die")),
            "'{expression}' should roll no Wrath Die: {description}"
        );
    }

    // Skill and Attribute Tests roll exactly the Wrath Dice asked for, one by
    // default, none for `w0` (Initiative, p.178). (expression, wrath dice)
    let standard_wng_tests = vec![
        ("wng 4d6", 1),
        ("wng w1 4d6", 1),
        ("wng w2 6d6", 2),
        ("wng w5 6d6", 5),
        ("wng dn3 5d6", 1),
        ("wng w3 dn1 5d6", 3),
        ("wng w0 4d6", 0),
    ];

    for (expression, wrath_dice) in standard_wng_tests {
        for roll in roll_across_seeds(expression, 4) {
            assert!(
                roll.successes.is_some(),
                "'{expression}' should count successes"
            );
            assert_eq!(
                roll.wng_wrath_dice.as_ref().map_or(0, Vec::len),
                wrath_dice,
                "'{expression}' should roll {wrath_dice} Wrath Dice"
            );
        }
    }
}

#[test]
fn test_wrath_glory_complications_and_glory() {
    // A Wrath Die showing 1 is a Complication and a 6 is Glory, each noted
    // exactly when it happens. Seeds are swept so both branches are reached.
    let mut seen = (false, false);

    for roll in roll_across_seeds("wng w2 6d6", 60) {
        let wrath_dice = roll
            .wng_wrath_dice
            .as_ref()
            .expect("a standard test rolls Wrath Dice");
        let has_note = |needle: &str| roll.notes.iter().any(|note| note.contains(needle));

        let complication = wrath_dice.contains(&1);
        let glory = wrath_dice.contains(&6);
        seen = (seen.0 || complication, seen.1 || glory);

        assert_eq!(
            has_note("Complication"),
            complication,
            "Wrath Dice {wrath_dice:?}, notes {:?}",
            roll.notes
        );
        assert_eq!(
            has_note("Glory"),
            glory,
            "Wrath Dice {wrath_dice:?}, notes {:?}",
            roll.notes
        );
    }

    assert_eq!(
        seen,
        (true, true),
        "the sweep should reach both a Complication and Glory"
    );
}

#[test]
fn test_wrath_glory_special_modes_with_roll_sets() {
    // Test W&G special modes work with roll sets
    let wng_roll_set_tests = vec![
        ("3 wng 4d6 !soak", "Soak roll sets"),
        ("2 wng w2 5d6 !dmg", "Damage roll sets with wrath"),
        ("4 wng dn2 4d6 !exempt", "Exempt roll sets with difficulty"),
    ];

    for (expression, description) in wng_roll_set_tests {
        assert_labelled_roll_sets(expression, description);
    }
}

#[test]
fn test_percentile_with_roll_sets() {
    // `+d%` rolls two tens dice and keeps the lower, `-d%` keeps the higher;
    // the ones die and any math follow. Every set rolls its own percentile.
    // (expression, keeps the lower tens die, math after the roll)
    let percentile_roll_sets = vec![
        ("3 +d%", true, 0),
        ("2 -d%", false, 0),
        ("4 +d% + 10", true, 10),
        ("3 -d% - 5", false, -5),
    ];

    for (expression, keeps_lower, math) in percentile_roll_sets {
        assert_labelled_roll_sets(expression, "percentile roll sets");

        for seed in 0..20 {
            let sets = parse_and_roll_with_rng(expression, &mut create_seeded_rng(seed))
                .unwrap_or_else(|e| panic!("'{expression}' should roll: {e}"));
            for set in sets {
                let tens_dice = &set.dice_groups[0].rolls;
                let tens = if keeps_lower {
                    tens_dice.iter().min()
                } else {
                    tens_dice.iter().max()
                }
                .expect("two tens dice");
                let ones = set.dice_groups[1].rolls[0];
                let percentile = tens * 10 + ones - 10;

                assert!(
                    (1..=100).contains(&percentile),
                    "'{expression}' read {tens_dice:?} and {ones} as {percentile}"
                );
                assert_eq!(
                    set.total,
                    percentile + math,
                    "'{expression}' at seed {seed}: tens {tens_dice:?}, ones {ones}"
                );
            }
        }
    }
}

#[test]
fn test_vtm5_scores_every_die() {
    // Every die at 6+ is a success, and each pair of 10s adds two more: a
    // critical. The hunger dice are the last ones rolled, in their own group.
    // A critical with a 10 on a hunger die is messy, and no successes with a 1
    // on a hunger die is a bestial failure.
    // (alias, pool, hunger)
    let vtm5_tests = vec![
        ("vtm3h1", 3, 1),
        ("vtm7h2", 7, 2),
        ("vtm5h0", 5, 0),
        ("vtm10h3", 10, 3),
        ("vtm1h1", 1, 1),
        ("vtm8h5", 8, 5),
    ];
    let outcome_notes = [
        "**MESSY CRITICAL**",
        "**CRITICAL SUCCESS**",
        "**BESTIAL FAILURE**",
        "**FAILURE**",
    ];
    let mut outcomes_seen = std::collections::BTreeSet::new();

    for (alias, pool, hunger) in vtm5_tests {
        for roll in roll_across_seeds(alias, 60) {
            let dice = &roll.individual_rolls;
            assert_eq!(dice.len(), pool, "'{alias}' pool: {dice:?}");

            // Each group displays sorted; the dice keep the order they were rolled
            let (regular, hunger_dice) = dice.split_at(pool - hunger);
            let sorted = |dice: &[i32]| {
                let mut dice = dice.to_vec();
                dice.sort_unstable();
                dice
            };
            let groups: Vec<Vec<i32>> = roll.dice_groups.iter().map(|g| sorted(&g.rolls)).collect();
            let expected_groups: Vec<Vec<i32>> = [regular, hunger_dice]
                .into_iter()
                .filter(|part| !part.is_empty())
                .map(sorted)
                .collect();
            assert_eq!(groups, expected_groups, "'{alias}' dice groups");

            let tens = dice.iter().filter(|&&d| d == 10).count();
            let successes = (dice.iter().filter(|&&d| d >= 6).count() + tens / 2 * 2) as i32;
            assert_eq!(roll.successes, Some(successes), "'{alias}' rolled {dice:?}");
            assert_eq!(roll.total, successes, "'{alias}' total is the successes");

            let expected = if tens >= 2 && hunger_dice.contains(&10) {
                Some("**MESSY CRITICAL**")
            } else if tens >= 2 {
                Some("**CRITICAL SUCCESS**")
            } else if successes == 0 && hunger_dice.contains(&1) {
                Some("**BESTIAL FAILURE**")
            } else if successes == 0 {
                Some("**FAILURE**")
            } else {
                None
            };
            for note in outcome_notes {
                assert_eq!(
                    roll.notes.iter().any(|n| n.starts_with(note)),
                    expected == Some(note),
                    "'{alias}' rolled {regular:?} + hunger {hunger_dice:?}: {:?}",
                    roll.notes
                );
            }
            outcomes_seen.insert(expected);
        }
    }

    assert_eq!(
        outcomes_seen.len(),
        outcome_notes.len() + 1,
        "the sweep should reach every outcome and a plain success: {outcomes_seen:?}"
    );
}

#[test]
fn test_vtm5_alias_expansion() {
    // Test that VTM5 aliases expand correctly
    let vtm5_alias_tests = vec![
        // (alias, expected_expansion)
        ("vtm5h2", "5d10 vtm5p5h2"),
        ("vtm8h3", "8d10 vtm5p8h3"),
        ("vtm10h0", "10d10 vtm5p10h0"),
        ("vtm1h1", "1d10 vtm5p1h1"),
    ];

    for (alias, expected_expansion) in vtm5_alias_tests {
        assert_alias_matches_expansion(alias, expected_expansion);
    }
}

#[test]
fn test_vtm5_with_roll_sets() {
    // Test VTM5 system works with roll sets
    let vtm5_roll_set_tests = vec![
        ("3 vtm5h2", "VTM5 roll sets"),
        ("2 vtm8h3", "VTM5 larger pools in sets"),
        ("4 vtm4h1", "Multiple VTM5 sets"),
    ];

    for (expression, description) in vtm5_roll_set_tests {
        for roll in assert_labelled_roll_sets(expression, description) {
            assert!(
                roll.successes.is_some(),
                "Each VTM5 set should have success counting"
            );
        }
    }
}

#[test]
fn test_lasers_feelings_alias_expansion() {
    // Test alias expansion for Lasers & Feelings
    let lf_alias_tests = vec![
        // (alias, expected_expansion)
        ("2lf4", "2d6 lf4"),   // Generic (defaults to Lasers)
        ("2lf4l", "2d6 lf4l"), // Explicit Lasers
        ("2lf4f", "2d6 lf4f"), // Explicit Feelings
        ("3lf2", "3d6 lf2"),   // Different dice count and target
        ("1lf5", "1d6 lf5"),   // Single die, max target
    ];

    for (alias, expected_expansion) in lf_alias_tests {
        let expanded = aliases::expand_alias(alias);
        assert_eq!(
            expanded,
            Some(expected_expansion.to_string()),
            "Lasers & Feelings alias '{}' should expand to '{}'",
            alias,
            expected_expansion
        );
    }
}

#[test]
fn test_lasers_feelings_mechanics() {
    // Lasers succeeds on a die at or under the number, Feelings at or over it;
    // the total stays 0. A die showing the number exactly is LASER FEELINGS,
    // and the note counts them. (expression, dice, number, rolling Lasers)
    let lf_tests = vec![
        ("2lf4", 2, 4, true),
        ("2lf4l", 2, 4, true),
        ("2lf4f", 2, 4, false),
        ("3lf3l", 3, 3, true),
        ("3lf3f", 3, 3, false),
        ("1lf2l", 1, 2, true),
        ("1lf5f", 1, 5, false),
    ];
    let mut saw_laser_feelings = false;

    for (expression, dice_count, number, lasers) in lf_tests {
        let roll_type = if lasers { "Lasers" } else { "Feelings" };

        for roll in roll_across_seeds(expression, 40) {
            let dice = &roll.individual_rolls;
            assert_eq!(dice.len(), dice_count, "'{expression}': {dice:?}");

            let successes = dice
                .iter()
                .filter(|&&d| if lasers { d <= number } else { d >= number })
                .count() as i32;
            assert_eq!(
                roll.successes,
                Some(successes),
                "'{expression}' rolled {dice:?}"
            );
            assert_eq!(roll.total, 0, "'{expression}' counts successes only");
            assert!(
                roll.notes
                    .contains(&format!("{roll_type}, number {number}, {dice_count}d6")),
                "'{expression}': {:?}",
                roll.notes
            );

            let exact = dice.iter().filter(|&&d| d == number).count();
            assert_eq!(
                roll.notes
                    .iter()
                    .any(|n| n.contains(&format!("**{exact}** LASER FEELINGS"))),
                exact > 0,
                "'{expression}' rolled {dice:?}: {:?}",
                roll.notes
            );
            saw_laser_feelings |= exact > 0;
        }
    }

    assert!(
        saw_laser_feelings,
        "the sweep should include a LASER FEELINGS"
    );
}

#[test]
fn test_lasers_feelings_with_roll_sets() {
    // Test Lasers & Feelings with roll sets
    let lf_roll_set_tests = vec![
        ("3 2lf4l", "Lasers roll sets"),
        ("2 3lf3f", "Feelings roll sets"),
        ("4 1lf5l", "Single die roll sets"),
    ];

    for (expression, description) in lf_roll_set_tests {
        for roll in assert_labelled_roll_sets(expression, description) {
            assert!(
                roll.successes.is_some(),
                "Each Lasers & Feelings set should have success counting"
            );

            // Should have appropriate notes
            let has_lf_note = roll
                .notes
                .iter()
                .any(|note| note.starts_with("Lasers,") || note.starts_with("Feelings,"));
            assert!(has_lf_note, "Each set should have Lasers & Feelings note");
        }
    }
}

#[test]
fn test_a5e_alias_expansion() {
    // `ex1`-`ex3` are expertise levels (d4, d6, d8); larger numbers name the
    // die directly, as house rules do. (alias, expansion, or None)
    let a5e_expansions = vec![
        ("a5e +5 ex1", Some("1d20+5 + 1d4")),
        ("a5e +7 ex2", Some("1d20+7 + 1d6")),
        ("a5e +3 ex3", Some("1d20+3 + 1d8")),
        ("a5e ex1", Some("1d20 + 1d4")),
        ("a5e -2 ex1", Some("1d20-2 + 1d4")),
        ("a5e +0 ex2", Some("1d20+0 + 1d6")),
        ("a5e +15 ex3", Some("1d20+15 + 1d8")),
        // Advantage and disadvantage
        ("+a5e +5 ex1", Some("2d20 k1+5 + 1d4")),
        ("-a5e +5 ex1", Some("2d20 kl1+5 + 1d4")),
        // Explicit dice sizes
        ("a5e +3 ex4", Some("1d20+3 + 1d4")),
        ("a5e +3 ex6", Some("1d20+3 + 1d6")),
        ("a5e +3 ex8", Some("1d20+3 + 1d8")),
        ("a5e +1 ex10", Some("1d20+1 + 1d10")),
        ("a5e +1 ex12", Some("1d20+1 + 1d12")),
        ("a5e +1 ex20", Some("1d20+1 + 1d20")),
        ("a5e +1 ex100", Some("1d20+1 + 1d100")),
        // Case-insensitive
        ("A5E +5 EX1", Some("1d20+5 + 1d4")),
        ("a5E +5 Ex1", Some("1d20+5 + 1d4")),
        ("+a5e +5 ex2", Some("2d20 k1+5 + 1d6")),
        ("+A5E +5 EX2", Some("2d20 k1+5 + 1d6")),
        ("-a5e +5 ex3", Some("2d20 kl1+5 + 1d8")),
        ("-A5E +5 EX3", Some("2d20 kl1+5 + 1d8")),
        // Not A5E rolls
        ("a5e +5 ex0", None),
        ("a5e +5 ex5", None),
        ("a5e +5", None),
        ("1d20+5 ex1", None),
    ];

    for (alias, expected) in a5e_expansions {
        assert_eq!(
            aliases::expand_alias(alias),
            expected.map(str::to_string),
            "A5E alias '{alias}'"
        );
    }
}

// ============================================================================
// ALIEN RPG TESTS
// ============================================================================

#[test]
fn test_alien_rpg_basic_rolls() {
    // Test basic alien rolls
    let alien_basic_tests = vec![
        ("alien3", "3d6 alien", "Basic 3 dice alien roll"),
        ("alien4", "4d6 alien", "Basic 4 dice alien roll"),
        ("alien6", "6d6 alien", "Basic 6 dice alien roll"),
        ("alien10", "10d6 alien", "Large alien roll"),
    ];

    for (alias, expected_expansion, description) in alien_basic_tests {
        assert_success_alias(alias, expected_expansion, description);
    }
}

#[test]
fn test_alien_rpg_stress_rolls() {
    // Test alien rolls with stress dice
    let alien_stress_tests = vec![
        ("alien3s1", "3d6 alien + 1d6 aliens1", "3 base + 1 stress"),
        ("alien4s2", "4d6 alien + 2d6 aliens2", "4 base + 2 stress"),
        ("alien5s3", "5d6 alien + 3d6 aliens3", "5 base + 3 stress"),
        ("alien6s5", "6d6 alien + 5d6 aliens5", "6 base + 5 stress"),
    ];

    for (alias, expected_expansion, description) in alien_stress_tests {
        let roll = assert_success_alias(alias, expected_expansion, description);

        // Note: We can't reliably test stress level tracking here because
        // it depends on the specific dice rolled and modifiers applied.
        // The stress level tracking will be tested in integration tests.

        // Below the stress cap, a roll is either pushable or panicked, and
        // either note says whether it can be pushed
        let has_push_note = roll
            .notes
            .iter()
            .any(|note| note.contains("push this roll"));
        assert!(has_push_note, "Should have a push note for '{}'", alias);
    }
}

#[test]
fn test_alien_rpg_push_mechanics() {
    // A push adds one stress level, and its stress dice carry the pushed mark
    // (`aliens3p`), so the roll never offers a push again or says the 1s forbid one
    let push_tests = vec![
        ("alien4s2p", "4d6 alien + 3d6 aliens3p"),
        ("alien3s1p", "3d6 alien + 2d6 aliens2p"),
        ("alien5s4p", "5d6 alien + 5d6 aliens5p"),
        ("alien4s9p", "4d6 alien + 10d6 aliens10p"),
    ];
    let mentions_push = |result: &RollResult| {
        result
            .notes
            .iter()
            .any(|note| note.to_lowercase().contains("push"))
    };

    for (push_alias, expected_expansion) in push_tests {
        assert_alias_matches_expansion(push_alias, expected_expansion);
        for result in roll_across_seeds(push_alias, 200) {
            assert!(
                !mentions_push(&result),
                "'{push_alias}' was already pushed, so no note should mention a push: {:?}",
                result.notes
            );
        }
    }

    // An unpushed roll below the stress cap still says whether it can be pushed
    for result in roll_across_seeds("alien4s3", 200) {
        assert!(
            mentions_push(&result),
            "'alien4s3' should offer a push or say why it can't: {:?}",
            result.notes
        );
    }
}

#[test]
fn test_alien_panic_table_matches_the_rulebook() {
    // The Panic Table is keyed by 1d6 + Stress Level and runs from "Keeping it
    // together" at 6 or less to Catatonic at 15+. Every entry from 7 up shifts
    // if a row is added or dropped, so pin each one by name.
    let panic_table = |total: i32| -> &'static str {
        match total {
            ..=6 => "Keeping it together",
            7 => "Nervous Twitch",
            8 => "Tremble",
            9 => "Drop Item",
            10 => "Freeze",
            11 => "Seek Cover",
            12 => "Scream",
            13 => "Flee",
            14 => "Berserk",
            _ => "Catatonic",
        }
    };

    // Stress levels chosen so the reachable totals (1d6 + stress) cover the
    // whole table between them, from 2 up to 16.
    let mut totals_seen = std::collections::BTreeSet::new();

    for stress in [1_u32, 5, 9, 10] {
        for result in roll_across_seeds(&format!("alien4s{stress}"), 200) {
            // "…= **9** → Drop Item - …"
            let Some((note, panic_total)) = note_with_number(&result, "PANIC ROLL", "= **", "**")
            else {
                continue;
            };
            totals_seen.insert(panic_total);

            assert!(
                note.contains(panic_table(panic_total)),
                "panic total {panic_total} should read '{}', got: {note}",
                panic_table(panic_total)
            );

            // One Panic Roll is made however many stress dice came up 1
            assert!(
                note.contains(&format!("1d6 + {stress} stress")),
                "the panic note should show a single d6: {note}"
            );

            // A stress die showing 1 rules out pushing the roll
            assert!(
                result
                    .notes
                    .iter()
                    .any(|note| note.contains("Can't push this roll")),
                "a roll that panics should forbid pushing: {:?}",
                result.notes
            );
        }
    }

    // "Heart Attack" was never a result on this table; Catatonic is the top row
    assert!(
        totals_seen.iter().any(|&total| total >= 15),
        "the sweep should reach the Catatonic band, saw: {totals_seen:?}"
    );
    assert!(
        totals_seen.contains(&7),
        "the sweep should reach Nervous Twitch, saw: {totals_seen:?}"
    );
}

#[test]
fn test_alien_rpg_with_roll_sets() {
    // Test Alien RPG with roll sets
    let result = parse_and_roll("3 alien4s2").unwrap();
    assert_eq!(result.len(), 3, "Should have 3 roll sets");

    for (i, roll) in result.iter().enumerate() {
        assert_eq!(roll.label, Some(format!("Set {}", i + 1)));
        assert!(
            roll.successes.is_some(),
            "Each set should have success counting"
        );

        // Note: Stress level tracking depends on modifier application order
        // which is complex with roll sets. This is better tested in integration tests.
    }
}

#[test]
fn test_alien_rpg_alias_validation() {
    // Test invalid alien aliases
    let invalid_aliases = vec![
        "alien0",    // Zero dice
        "alien4s0",  // Zero stress (should use basic alien)
        "alien4s11", // Stress too high (max 10)
        "alien21",   // Too many base dice (max 20)
        "alienx",    // Invalid format
    ];

    for invalid_alias in invalid_aliases {
        let expanded = aliases::expand_alias(invalid_alias);
        assert!(
            expanded.is_none(),
            "Invalid alien alias '{}' should not expand",
            invalid_alias
        );
    }
}

#[test]
fn test_alien_rpg_stress_level_limits() {
    // Test stress level validation
    let stress_limit_tests = vec![
        ("alien4s1", true, "Stress level 1 is valid"),
        ("alien4s5", true, "Stress level 5 is valid"),
        ("alien4s10", true, "Stress level 10 is valid (max)"),
    ];

    for (alias, should_work, description) in stress_limit_tests {
        let expansion = aliases::expand_alias(alias);
        assert_eq!(
            expansion.is_some(),
            should_work,
            "Stress limit test '{}': {} - Result: {:?}",
            alias,
            description,
            expansion
        );

        if should_work {
            let result = parse_and_roll(alias);
            assert!(
                result.is_ok(),
                "Valid alias '{}' should parse successfully: {}",
                alias,
                description
            );
        }
    }
}

#[test]
fn test_alien_rpg_notes_and_formatting() {
    // Test that Alien RPG rolls have proper notes and formatting
    let result = parse_and_roll("alien4s2").unwrap();
    let roll = &result[0];

    // A pushable or panicked roll says whether it can be pushed
    let has_alien_note = roll
        .notes
        .iter()
        .any(|note| note.contains("push this roll"));
    assert!(has_alien_note, "Should have a push note: {:?}", roll.notes);

    // Should have success counting
    assert!(roll.successes.is_some(), "Should have success counting");
}

#[test]
fn test_alien_rpg_mathematical_modifiers() {
    // Alien counts sixes and applies no math to that count. Added dice join
    // the pool (a gear bonus is more dice), so `+ 1d6` works; a number or
    // `- * /` would be dropped, so it is refused with a hint that keeps stress.
    for (expression, hint) in [
        ("alien4 + 2", "`+ 2d6`"),
        ("alien4s2 + 2", "`+ 2d6`"),
        ("alien4s2 - 1", "`+ 1d6`"),
        ("alien3s1 * 2", "`+ 1d6`"),
        ("alien4 - 1d6", "`+ 1d6`"),
    ] {
        let error = parse_and_roll(expression)
            .expect_err("math on an Alien roll should be refused")
            .to_string();
        assert!(error.contains(hint), "'{expression}': {error}");
    }
    for expression in [
        "alien4",
        "alien4s2",
        "alien4s2p",
        "alien4 + 1d6",
        "alien4s2 + 2d6",
    ] {
        assert_valid(expression);
    }
}
#[test]
fn test_fitd_alias_expansion() {
    let fitd_expansions = vec![
        ("fitd1", "1d6 fitd"),
        ("fitd2", "2d6 fitd"),
        ("fitd3", "3d6 fitd"),
        ("fitd4", "4d6 fitd"),
        ("fitd5", "5d6 fitd"),
        ("fitd6", "6d6 fitd"),
        ("fitd0", "2d6 fitd0"), // Zero dice special case
    ];

    for (alias, expected_expansion) in fitd_expansions {
        let expanded = aliases::expand_alias(alias);
        assert_eq!(
            expanded,
            Some(expected_expansion.to_string()),
            "FitD alias '{}' should expand to '{}'",
            alias,
            expected_expansion
        );
    }
}

#[test]
fn test_fitd_parameterized_expansion() {
    // Test parameterized expansion for larger dice pools
    let parameterized_tests = vec![
        ("fitd7", "7d6 fitd"),
        ("fitd8", "8d6 fitd"),
        ("fitd10", "10d6 fitd"),
    ];

    for (alias, expected_expansion) in parameterized_tests {
        let expanded = aliases::expand_alias(alias);
        assert_eq!(
            expanded,
            Some(expected_expansion.to_string()),
            "Parameterized FitD alias '{}' should expand to '{}'",
            alias,
            expected_expansion
        );
    }

    // Test invalid cases
    assert_eq!(aliases::expand_alias("fitd11"), None); // Over limit
    assert_eq!(aliases::expand_alias("fitd100"), None); // Way over limit
}

#[test]
fn test_fitd_outcomes() {
    // A pool reads its highest die: 1-3 a failure, 4-5 a partial success, 6 a
    // success, and two or more 6s a critical. Zero dice rolls 2d6 and reads the
    // lowest, which cannot crit. Only a critical or a zero-dice roll carries a
    // note, and the output names the outcome and the die it was read from.
    let mut outcomes_seen = std::collections::BTreeSet::new();

    for (expression, dice) in [
        ("fitd0", 2),
        ("fitd1", 1),
        ("fitd2", 2),
        ("fitd4", 4),
        ("fitd6", 6),
    ] {
        let zero_dice = expression == "fitd0";

        for roll in roll_across_seeds(expression, 200) {
            let rolled = &roll.kept_rolls;
            assert_eq!(rolled.len(), dice, "'{expression}' rolled {rolled:?}");

            let key_die = if zero_dice {
                rolled.iter().min()
            } else {
                rolled.iter().max()
            }
            .copied()
            .expect("dice were rolled");
            assert_eq!(
                roll.fitd_highest_die,
                Some(key_die),
                "'{expression}' rolled {rolled:?}"
            );

            let sixes = rolled.iter().filter(|&&d| d == 6).count();
            let critical = !zero_dice && sixes >= 2;
            // (outcome, a phrase of its result text)
            let (outcome, result) = match (key_die, zero_dice) {
                (1..=3, false) => ("FAILURE", "Bad outcome"),
                (4..=5, false) => ("PARTIAL SUCCESS", "with consequences"),
                (6, false) if critical => ("CRITICAL SUCCESS", "extra advantage"),
                (6, false) => ("SUCCESS", "You do it well"),
                (1..=3, true) => ("FAILURE", "hard move"),
                (4..=5, true) => ("PARTIAL SUCCESS", "serious consequences"),
                (6, true) => ("SUCCESS", "costly"),
                _ => panic!("'{expression}' read a d6 as {key_die}"),
            };
            assert_eq!(
                roll.fitd_outcome.as_deref(),
                Some(outcome),
                "'{expression}' rolled {rolled:?}"
            );
            assert!(
                roll.fitd_result
                    .as_deref()
                    .is_some_and(|r| r.contains(result)),
                "'{expression}' {outcome} should say '{result}': {:?}",
                roll.fitd_result
            );

            let note = if zero_dice {
                Some("Zero dice: rolled 2d6 and kept the lower")
            } else if critical {
                Some("sixes make it a critical")
            } else {
                None
            };
            match note {
                Some(note) => assert!(
                    roll.notes.len() == 1 && roll.notes[0].contains(note),
                    "'{expression}' should carry one {note} note: {:?}",
                    roll.notes
                ),
                None => assert!(roll.notes.is_empty(), "'{expression}': {:?}", roll.notes),
            }

            let output = roll.to_string();
            assert!(
                output.contains("Roll: `[")
                    && output.contains(outcome)
                    && output.contains(&format!("die: `{key_die}`")),
                "'{expression}' output should show the dice, {outcome} and die {key_die}: {output}"
            );

            outcomes_seen.insert((zero_dice, outcome));
        }
    }

    assert_eq!(
        outcomes_seen.len(),
        7,
        "the sweep should reach four pool outcomes and three zero-dice ones: {outcomes_seen:?}"
    );
}

#[test]
fn test_fitd_with_roll_sets() {
    for roll in assert_labelled_roll_sets("3 fitd4", "FitD roll sets") {
        assert!(
            roll.fitd_outcome.is_some(),
            "Each set should have FitD outcome"
        );

        assert!(
            roll.fitd_highest_die.is_some(),
            "Each set should record highest die"
        );
    }
}

#[test]
fn test_fitd_with_labels_and_comments() {
    let test_cases = vec![
        "(Action Roll) fitd3 ! Sneaking past guards",
        "fitd4 ! Desperate leap across rooftops",
        "(Resistance) fitd0 ! Taking stress damage",
    ];

    for test in test_cases {
        let result = parse_and_roll(test);
        assert!(
            result.is_ok(),
            "FitD with labels/comments should work: '{}'",
            test
        );

        let results = result.unwrap();
        let roll = &results[0];

        // Should still have FitD mechanics
        assert!(
            roll.fitd_outcome.is_some(),
            "Should have FitD outcome for '{}'",
            test
        );

        // Should preserve labels and comments
        let formatted = roll.to_string();
        if test.contains('!') {
            assert!(
                formatted.contains("Reason:"),
                "Should preserve comment for '{}'",
                test
            );
        }
        if test.starts_with('(') {
            assert!(
                formatted.contains("Action Roll") || formatted.contains("Resistance"),
                "Should preserve label for '{}'",
                test
            );
        }
    }
}

#[test]
fn test_fitd_semicolon_separated() {
    let result = parse_and_roll("fitd3 ! Action; fitd4 ! Resistance; fitd0 ! Desperate");
    assert!(result.is_ok(), "FitD semicolon separation should work");

    let results = result.unwrap();
    assert_eq!(results.len(), 3, "Should have 3 separate rolls");

    for (i, roll) in results.iter().enumerate() {
        assert!(
            roll.fitd_outcome.is_some(),
            "Roll {} should have FitD outcome",
            i + 1
        );

        // Each should have its own original expression
        assert!(
            roll.original_expression.is_some(),
            "Roll {} should have original expression",
            i + 1
        );
    }
}

#[test]
fn test_fitd_unique_namespace() {
    // Verify FitD uses completely unique namespace
    let fitd_patterns = vec![
        "fitd", "fitd0", "fitd1", "fitd2", "fitd3", "fitd4", "fitd5", "fitd6", "fitd7", "fitd8",
    ];

    assert_no_prefix_conflicts("FitD", &fitd_patterns, EXISTING_ALIAS_PATTERNS);
}

#[test]
fn test_fitd_clean_output() {
    // Only a critical earns a note; a success, partial or failure stays clean
    for roll in roll_across_seeds("fitd3", 30) {
        let six_count = roll.kept_rolls.iter().filter(|&&die| die == 6).count();
        if six_count <= 1 {
            assert!(
                roll.notes.is_empty(),
                "fitd3 rolled {:?} and should have no notes: {:?}",
                roll.kept_rolls,
                roll.notes
            );
        }
        assert!(roll.fitd_outcome.is_some(), "Should have FitD outcome");
        assert!(
            roll.fitd_highest_die.is_some(),
            "Should have highest die recorded"
        );
    }
}

#[test]
fn test_wod_cancel_mechanics() {
    // With `c`, each 10 cancels one 1 before failures come off the successes,
    // so the roll scores exactly one more success per cancelled pair than the
    // same dice without it. (cancel roll, same roll without cancel, target)
    let cases = [
        ("4wod8c", "4wod8", 8),
        ("5wod6c", "5wod6", 6),
        ("6d10 f1 t7 c", "6d10 f1 t7", 7),
    ];
    let mut reached_cancel = false;

    for (with_cancel, without_cancel, target) in cases {
        for seed in 0..40 {
            let roll = roll_at_seed(with_cancel, seed);
            let plain = roll_at_seed(without_cancel, seed);
            assert_eq!(
                roll.kept_rolls, plain.kept_rolls,
                "'{with_cancel}' and '{without_cancel}' should roll the same dice at seed {seed}"
            );

            let count = |matches: &dyn Fn(i32) -> bool| {
                roll.kept_rolls.iter().filter(|&&die| matches(die)).count() as i32
            };
            let hits = count(&|die| die >= target);
            let ones = count(&|die| die == 1);
            let pairs = count(&|die| die == 10).min(ones);
            reached_cancel |= pairs > 0;

            let context = format!(
                "'{with_cancel}' rolled {:?} at seed {seed}",
                roll.kept_rolls
            );
            assert_eq!(roll.failures, Some(ones - pairs), "failures: {context}");
            assert_eq!(
                roll.successes,
                Some(hits - (ones - pairs)),
                "successes: {context}"
            );
            assert_eq!(
                roll.successes,
                plain.successes.map(|successes| successes + pairs),
                "one success back per cancelled pair: {context}"
            );
            assert_eq!(
                roll.notes.iter().any(|note| note.contains("CANCELLED")),
                pairs > 0,
                "cancel note: {context}"
            );
        }
    }

    assert!(reached_cancel, "the sweep should reach a 10 cancelling a 1");
}

#[test]
fn test_added_dice_with_a_target_join_the_pool() {
    // Bonus dice are more dice in the same pool: writing the target again on
    // them (`+ 2d10 t7`) must count exactly what the single pool counts, the
    // roll's f#, b# and `c` included. (added dice, the same pool in one roll)
    let cases = [
        ("6d10 t7 f1 + 2d10 t7", "8d10 t7 f1"),
        ("6d10 t7 b1 + 2d10 t7", "8d10 t7 b1"),
        ("4wod8 + 1d10 t8", "5wod8"),
        ("4wod8c + 1d10 t8", "5wod8c"),
        ("4d10 f1 t8 c + 2d10 t8", "6d10 f1 t8 c"),
        // Bonus dice that repeat the whole modifier string cancel once, with the pool
        ("4wod8c + 2d10 t8 c", "6wod8c"),
        ("4d10 f1 t8 c + 2d10 t8 f1 c", "6d10 f1 t8 c"),
    ];
    let mut reached_cancel = false;

    for (added, single_pool) in cases {
        for seed in 0..300 {
            let roll = roll_at_seed(added, seed);
            let pool = roll_at_seed(single_pool, seed);
            let context = format!(
                "'{added}' rolled {:?} at seed {seed}, '{single_pool}' {:?}",
                roll.individual_rolls, pool.kept_rolls
            );
            assert_eq!(
                (roll.successes, roll.failures, roll.botches),
                (pool.successes, pool.failures, pool.botches),
                "{context}"
            );
            let cancel_notes =
                |r: &RollResult| r.notes.iter().filter(|n| n.contains("CANCELLED")).count();
            assert_eq!(
                cancel_notes(&roll),
                cancel_notes(&pool),
                "cancel notes: {context}"
            );
            reached_cancel |= cancel_notes(&roll) > 0;
        }
    }

    assert!(reached_cancel, "the sweep should reach a 10 cancelling a 1");
}

#[test]
fn test_daggerheart_keeps_math_modifiers() {
    // Hope vs Fear is decided by the bare d12s, but the total a player acts on
    // is 2d12 + trait + experience. Regression test for issue #255, where the
    // total was recomputed from the two dice alone and every modifier the
    // player added was silently dropped.
    let modifier_tests = vec![
        ("dheart", 0..=0, "no modifier"),
        ("dheart + 3", 3..=3, "flat trait modifier"),
        ("dheart - 2", -2..=-2, "flat penalty"),
        ("dheart + 1d6", 1..=6, "experience die"),
        ("dheart + 3 + 1d4", 4..=7, "trait plus advantage die"),
    ];

    for (expression, delta, description) in modifier_tests {
        for result in roll_across_seeds(expression, 8) {
            let (note, hope) = note_with_number(&result, "Hope ", "Hope ", ",")
                .unwrap_or_else(|| panic!("'{expression}' should report a Daggerheart note"));
            let (_, fear) = note_with_number(&result, "Hope ", "Fear ", ":")
                .unwrap_or_else(|| panic!("'{expression}' should report a Fear die"));

            assert!(
                delta.contains(&(result.total - hope - fear)),
                "'{expression}' ({description}) should add {delta:?} to Hope {hope} + Fear {fear}, got total {} in '{note}'",
                result.total
            );

            // The total quoted back to the player has to be the one they act on
            if hope != fear {
                let (_, reported) = note_with_number(&result, "Hope ", ": ", " with")
                    .unwrap_or_else(|| panic!("'{expression}' should quote its total"));
                assert_eq!(
                    reported, result.total,
                    "'{expression}' ({description}) should quote total {} in '{note}'",
                    result.total
                );
            }
        }
    }
}

#[test]
fn test_wild_words_rpg_system() {
    // Cutting removes the highest dice first; the highest die left is the
    // result: 6 a Triumph, 4-5 a Conflict, 1-3 a Disaster. Any two dice left
    // showing the same face add a Twist. (alias, expansion, dice cut)
    let rolls = vec![
        ("ww3", "3d6 ww", 0),
        ("ww4", "4d6 ww", 0),
        ("ww6", "6d6 ww", 0),
        ("ww4c1", "4d6 wwc1", 1),
        ("ww5c2", "5d6 wwc2", 2),
        ("ww6c3", "6d6 wwc3", 3),
    ];
    let mut readings_seen = std::collections::BTreeSet::new();
    let mut saw_twist = false;

    for (alias, expansion, cut) in rolls {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expansion.to_string()),
            "Wild Words alias '{alias}' should expand to '{expansion}'"
        );

        for roll in roll_across_seeds(alias, 40) {
            let mut left = roll.individual_rolls.clone();
            left.sort_unstable_by(|a, b| b.cmp(a));
            let cut_dice: Vec<i32> = left.drain(..cut).collect();

            let highest = left[0];
            let reading = match highest {
                6 => "Triumph",
                4 | 5 => "Conflict",
                _ => "Disaster",
            };
            let twist = left.windows(2).any(|pair| pair[0] == pair[1]);
            let expected = format!(
                "{reading} ({highest}){}",
                if twist {
                    ", with a twist from the doubles"
                } else {
                    ""
                }
            );

            assert_eq!(
                roll.total, highest,
                "'{alias}' rolled {:?}",
                roll.individual_rolls
            );
            assert!(
                roll.notes.contains(&expected),
                "'{alias}' rolled {:?}, expected '{expected}': {:?}",
                roll.individual_rolls,
                roll.notes
            );
            let dice = if cut == 1 { "die" } else { "dice" };
            assert_eq!(
                roll.notes.contains(&format!("Cut {cut} highest {dice}")),
                cut > 0,
                "'{alias}': {:?}",
                roll.notes
            );
            // The cut dice show struck through, not only in the note
            assert_eq!(
                roll.dice_groups[0].dropped_rolls, cut_dice,
                "'{alias}' rolled {:?}",
                roll.individual_rolls
            );

            readings_seen.insert(reading);
            saw_twist |= twist;
        }
    }

    assert_eq!(
        readings_seen.len(),
        3,
        "the sweep should reach every reading"
    );
    assert!(saw_twist, "the sweep should include a Twist");

    // Test error cases
    let error_tests = vec![
        ("ww0", "Cannot roll 0 dice"),
        ("ww25", "Too many dice"),
        ("ww3c3", "Cannot cut all dice"),
        ("ww2c2", "Cannot cut all dice"),
        ("ww4c5", "Cannot cut more than rolled"),
        ("3d20 ww", "Wild Words is d6 only (used to panic)"),
        ("2d100 ww", "Wild Words is d6 only"),
        ("3d20 wwc1", "Wild Words is d6 only"),
    ];

    for (expression, description) in error_tests {
        let result = parse_and_roll(expression);
        assert!(
            result.is_err(),
            "Invalid Wild Words '{}' should fail: {}",
            expression,
            description
        );
    }
}

#[test]
fn test_wild_words_roll_sets() {
    for roll in assert_labelled_roll_sets("3 ww4", "Wild Words roll sets") {
        assert!(
            roll.notes
                .iter()
                .any(|note| ["Triumph", "Conflict", "Disaster"]
                    .iter()
                    .any(|word| note.starts_with(word))),
            "Each set should have its own Wild Words reading: {:?}",
            roll.notes
        );
    }
}

#[test]
fn test_mutants_masterminds_basic() {
    // Test basic MnM alias expansion
    use dicemaiden_rs::dice::aliases;

    assert_eq!(
        aliases::expand_alias("mnm"),
        Some("1d20 mnm".to_string()),
        "Basic MnM alias should expand correctly"
    );

    // Test MnM with modifiers
    assert_eq!(
        aliases::expand_alias("mnm +5"),
        Some("1d20+5 mnm".to_string()),
        "MnM with positive modifier should expand correctly"
    );

    assert_eq!(
        aliases::expand_alias("mnm -3"),
        Some("1d20-3 mnm".to_string()),
        "MnM with negative modifier should expand correctly"
    );
}

#[test]
fn test_mutants_masterminds_parsing() {
    // Test that MnM modifier is parsed correctly
    let result = parse_and_roll("1d20 mnm");
    assert!(result.is_ok(), "Basic MnM should parse correctly");

    let results = result.unwrap();
    assert_eq!(results.len(), 1, "Should have one result");

    // Should use the MnM system (check for success/failure counting)
    let roll = &results[0];
    assert!(
        roll.successes.is_some() || roll.failures.is_some(),
        "MnM should have either successes or failures counted"
    );
}

#[test]
fn test_mutants_masterminds_degrees() {
    // Test degree calculation logic by using fixed dice values
    // We can't directly test the randomness, but we can test the parsing and structure

    let test_cases = vec![
        ("mnm", "Basic MnM roll"),
        ("mnm +5", "MnM with bonus"),
        ("mnm -2", "MnM with penalty"),
    ];

    for (expression, description) in test_cases {
        let result = parse_and_roll(expression);
        assert!(
            result.is_ok(),
            "MnM expression '{}' should parse: {}",
            expression,
            description
        );

        let results = result.unwrap();
        let roll = &results[0];

        // Should have either successes or failures, but not both
        let has_success = roll.successes.is_some() && roll.successes.unwrap() > 0;
        let has_failure = roll.failures.is_some() && roll.failures.unwrap() > 0;

        assert!(
            has_success || has_failure,
            "MnM roll '{}' should have either success or failure degrees: {}",
            expression,
            description
        );

        assert!(
            !(has_success && has_failure),
            "MnM roll '{}' should not have both success and failure: {}",
            expression,
            description
        );

        // Should have appropriate notes
        let has_result_note = roll
            .notes
            .iter()
            .any(|note| note.contains("SUCCESS") || note.contains("FAILURE"));
        assert!(
            has_result_note,
            "MnM roll '{}' should have success/failure note: {}",
            expression, description
        );
    }
}

#[test]
fn test_mutants_masterminds_degree_thresholds() {
    // The printed table reads "check result equal or greater than": DC for one
    // degree of success, DC-5 for one degree of failure.  Both sides use 5-wide
    // bands, but the failure bands are anchored a point lower, so beating the DC
    // by 0-4 is one degree while missing it by 1-5 is one degree.
    let boundaries = vec![
        (10, 1, "meeting the DC is one degree of success"),
        (14, 1, "beating it by 4 is still one degree"),
        (15, 2, "beating it by 5 is two degrees"),
        (19, 2, "beating it by 9 is still two degrees"),
        (20, 3, "beating it by 10 is three degrees"),
        (9, -1, "missing by 1 is one degree of failure"),
        (5, -1, "missing by 5 is still one degree"),
        (4, -2, "missing by 6 is two degrees"),
        (0, -2, "missing by 10 is still two degrees"),
        (-1, -3, "missing by 11 is three degrees"),
    ];

    // A d20 alone cannot reach every total, so the flat modifier moves the
    // whole range: `mnm +N` totals N+1 through N+20.
    let degrees_for = |total: i32| -> i32 {
        let against_dc = total - 10;
        if against_dc >= 0 {
            (against_dc / 5) + 1
        } else {
            -(((-against_dc - 1) / 5) + 1)
        }
    };

    // Pin the d20 to a known face, then shift the total with a flat modifier
    let seed = (0..200_u64)
        .find(|&seed| roll_at_seed("mnm", seed).total == 10)
        .expect("some seed should roll a natural 10");

    for (total, expected_degrees, description) in boundaries {
        let offset = total - 10;
        let expression = if offset >= 0 {
            format!("mnm +{offset}")
        } else {
            format!("mnm -{}", -offset)
        };

        let result = roll_at_seed(&expression, seed);

        assert_eq!(
            result.total, total,
            "'{expression}' should total {total}: {description}"
        );

        let actual = match (result.successes, result.failures) {
            (Some(degrees), None) => degrees,
            (None, Some(degrees)) => -degrees,
            other => panic!("'{expression}' should report exactly one of the two, got {other:?}"),
        };

        assert_eq!(
            actual, expected_degrees,
            "'{expression}' (total {total}): {description}"
        );
        assert_eq!(
            actual,
            degrees_for(total),
            "'{expression}' should agree with the reference table"
        );
    }
}

#[test]
fn test_mutants_masterminds_with_roll_sets() {
    // Test MnM with roll sets
    for roll in assert_labelled_roll_sets("3 mnm +2", "MnM roll sets") {
        assert!(
            roll.successes.is_some() || roll.failures.is_some(),
            "Each MnM set should have success/failure counting"
        );
    }
}

#[test]
fn test_mutants_masterminds_semicolon_separated() {
    // Test MnM in semicolon-separated rolls
    let result = parse_and_roll("mnm ; 1d20+5 ; mnm -2");
    assert!(result.is_ok(), "MnM in semicolon rolls should work");

    let results = result.unwrap();
    assert_eq!(results.len(), 3, "Should have 3 separate rolls");

    // First and third should be MnM, second should be regular
    assert!(
        results[0].successes.is_some() || results[0].failures.is_some(),
        "First roll should be MnM system"
    );

    assert!(
        results[1].successes.is_none() && results[1].failures.is_none(),
        "Second roll should be regular d20 (no success/failure counting)"
    );

    assert!(
        results[2].successes.is_some() || results[2].failures.is_some(),
        "Third roll should be MnM system"
    );
}

#[test]
fn test_mothership_basic_rolls() {
    // Test basic Mothership alias expansion
    use dicemaiden_rs::dice::aliases;

    assert_eq!(
        aliases::expand_alias("ms"),
        Some("1d100 ms".to_string()),
        "Basic Mothership alias should expand correctly"
    );

    assert_eq!(
        aliases::expand_alias("ms45"),
        Some("1d100 ms45".to_string()),
        "Mothership with stat should expand correctly"
    );

    assert_eq!(
        aliases::expand_alias("+ms"),
        Some("2d100 msa".to_string()), // Changed from ms+
        "Mothership advantage should expand correctly"
    );

    assert_eq!(
        aliases::expand_alias("-ms"),
        Some("2d100 msd".to_string()), // Changed from ms-
        "Mothership disadvantage should expand correctly"
    );

    assert_eq!(
        aliases::expand_alias("+ms45"),
        Some("2d100 ms45a".to_string()), // Changed from ms45+
        "Mothership advantage with stat should expand correctly"
    );

    assert_eq!(
        aliases::expand_alias("-ms45"),
        Some("2d100 ms45d".to_string()), // Changed from ms45-
        "Mothership disadvantage with stat should expand correctly"
    );
}

#[test]
fn test_mothership_rolls_under_the_stat() {
    // A d100 against the Stat, 50 when none is given; `+` and `-` roll two
    // and keep one (which one is tested above). The total is the die kept.
    // Doubles make the result critical, success or failure alike.
    // (expression, stat, dice rolled)
    let cases = vec![
        ("ms", 50, 1),
        ("ms45", 45, 1),
        ("ms1", 1, 1),
        ("ms99", 99, 1),
        ("+ms", 50, 2),
        ("-ms", 50, 2),
        ("+ms45", 45, 2),
        ("-ms45", 45, 2),
        ("+ms50", 50, 2),
        ("-ms25", 25, 2),
        ("+ms75", 75, 2),
    ];
    let mut results_seen = std::collections::BTreeSet::new();

    for (expression, stat, dice) in cases {
        for roll in roll_across_seeds(expression, 40) {
            assert_eq!(rolled_dice(&roll).len(), dice, "'{expression}': {roll:?}");

            let kept = roll.kept_rolls[0];
            assert!((1..=100).contains(&kept), "'{expression}' kept {kept}");
            assert_eq!(roll.total, kept, "'{expression}' total is the die kept");

            let succeeds = mothership_succeeds(kept, stat);
            assert_eq!(
                roll.successes,
                succeeds.then_some(1),
                "'{expression}' kept {kept}"
            );
            assert_eq!(
                roll.failures,
                (!succeeds).then_some(1),
                "'{expression}' kept {kept}"
            );

            let critical = kept == 100 || kept / 10 == kept % 10;
            let result = match (succeeds, critical) {
                (true, true) => "**CRITICAL SUCCESS**",
                (true, false) => "**SUCCESS**",
                (false, true) => "**CRITICAL FAILURE**",
                (false, false) => "**FAILURE**",
            };
            assert!(
                (roll.notes[0].contains(&format!("(target {stat} or less"))
                    || roll.notes[0] == format!("Target {stat} or less"))
                    && roll.notes[1] == result,
                "'{expression}' kept {kept}, expected {result}: {:?}",
                roll.notes
            );
            results_seen.insert(result);
        }
    }

    assert_eq!(results_seen.len(), 4, "the sweep should reach every result");
}

/// Whether a Mothership d100 roll succeeds against `stat`: at or under it,
/// except that 00 (rolled as 100) always succeeds and 99 always fails (PSG §4.1).
fn mothership_succeeds(roll: i32, stat: i32) -> bool {
    match roll {
        100 => true,
        99 => false,
        _ => roll <= stat,
    }
}

#[test]
fn test_mothership_advantage_never_selects_the_worse_outcome() {
    // Doubles make a roll critical: a critical success on a hit, a critical
    // failure on a miss. A Critical Failure is an ordinary failure *plus* a
    // Panic Check, so it is the worst outcome on the table — Advantage must
    // never take it over a plain failure, and Disadvantage must prefer it.
    const STAT: i32 = 45;

    // Ranked best (0) to worst (3)
    let rank = |roll: i32| -> u8 {
        let is_double = roll == 100 || (roll / 10) == (roll % 10);
        match (mothership_succeeds(roll, STAT), is_double) {
            (true, true) => 0,  // crit success
            (true, false) => 1, // success
            (false, false) => 2,
            (false, true) => 3, // crit failure
        }
    };

    let mut saw_split_decision = false;

    for (expression, wants_better) in [("+ms45", true), ("-ms45", false)] {
        for result in roll_across_seeds(expression, 400) {
            let pair = rolled_dice(&result);
            assert_eq!(pair.len(), 2, "'{expression}' should roll two dice");

            let selected = result.total;
            let (best, worst) = (
                rank(pair[0]).min(rank(pair[1])),
                rank(pair[0]).max(rank(pair[1])),
            );
            let wanted = if wants_better { best } else { worst };

            assert_eq!(
                rank(selected),
                wanted,
                "'{expression}' picked {selected} from {pair:?} against Strength {STAT}"
            );

            // The interesting case: one die is a crit failure, the other a
            // plain failure. Advantage must take the plain one.
            if best != worst && (worst == 3 && best == 2) {
                saw_split_decision = true;
            }
        }
    }

    assert!(
        saw_split_decision,
        "the sweep should include a crit-failure/plain-failure pair"
    );
}

#[test]
fn test_mothership_with_roll_sets() {
    // Test Mothership with roll sets
    for roll in assert_labelled_roll_sets("3 +ms45", "Mothership roll sets") {
        assert!(
            roll.successes.is_some() || roll.failures.is_some(),
            "Each Mothership set should have success/failure"
        );

        // Should roll 2 dice for advantage
        assert_eq!(
            rolled_dice(&roll).len(),
            2,
            "Each advantage set should roll 2 dice"
        );
    }
}

#[test]
fn test_mothership_case_insensitive() {
    // Test that Mothership aliases work with different cases
    use dicemaiden_rs::dice::aliases;

    let case_variants = vec![
        ("ms", "1d100 ms"),
        ("MS", "1d100 ms"),
        ("Ms", "1d100 ms"),
        ("+ms45", "2d100 ms45a"), // Changed from ms45+
        ("+MS45", "2d100 ms45a"), // Changed from ms45+
        ("-ms30", "2d100 ms30d"), // Changed from ms30-
        ("-MS30", "2d100 ms30d"), // Changed from ms30-
    ];

    for (input, expected) in case_variants {
        let result = aliases::expand_alias(input);
        assert_eq!(
            result,
            Some(expected.to_string()),
            "Case variant '{}' should expand correctly",
            input
        );
    }
}

#[test]
fn test_mothership_unique_namespace() {
    // Verify Mothership uses unique namespace and doesn't conflict
    let ms_patterns = vec!["ms", "ms45", "+ms", "-ms", "+ms45", "-ms45"];

    assert_no_prefix_conflicts("Mothership", &ms_patterns, EXISTING_ALIAS_PATTERNS);
}

#[test]
fn test_mothership_with_flags() {
    // Test Mothership works with all existing flags
    let flag_tests = vec![
        ("p ms45", "Private flag"),
        ("s +ms45", "Simple flag"),
        ("nr -ms45", "No results flag"),
        ("ul ms45", "Unsorted flag"),
        ("p s ms45", "Multiple flags"),
    ];

    for (expression, description) in flag_tests {
        let result = parse_and_roll(expression);
        assert!(
            result.is_ok(),
            "Mothership with flags '{}' should work: {}",
            expression,
            description
        );

        let results = result.unwrap();
        let roll = &results[0];

        // Verify Mothership mechanics still work
        assert!(
            roll.successes.is_some() || roll.failures.is_some(),
            "Mothership mechanics should work with flags for '{}'",
            expression
        );

        // Verify flags are applied - CHECK THE CORRECT FLAG
        if expression.contains(" p ") || expression.starts_with("p ") {
            // Fixed condition
            assert!(
                roll.private,
                "Private flag should be set for '{}'",
                expression
            );
        }
        if expression.contains(" s ") || expression.starts_with("s ") {
            // Fixed condition
            assert!(
                roll.simple,
                "Simple flag should be set for '{}'",
                expression
            );
        }
    }
}

#[test]
fn test_mothership_semicolon_separated() {
    // Test Mothership in semicolon-separated rolls
    let result = parse_and_roll("ms45 ; 1d20+5 ; +ms50");
    assert!(result.is_ok(), "Mothership in semicolon rolls should work");

    let results = result.unwrap();
    assert_eq!(results.len(), 3, "Should have 3 separate rolls");

    // First and third should be Mothership, second should be regular
    assert!(
        results[0].successes.is_some() || results[0].failures.is_some(),
        "First roll should be Mothership system"
    );

    assert!(
        results[1].successes.is_none() && results[1].failures.is_none(),
        "Second roll should be regular d20 (no Mothership mechanics)"
    );

    assert!(
        results[2].successes.is_some() || results[2].failures.is_some(),
        "Third roll should be Mothership system"
    );
}

#[test]
fn test_exalted_with_custom_double_success() {
    // Test new syntax (if added)
    let tests = vec![
        ("ex5ds9", "5d10 t7ds9"),     // Custom double success
        ("ex5t8ds10", "5d10 t8ds10"), // Custom target + double
    ];

    for (alias, expected) in tests {
        let expanded = aliases::expand_alias(alias);
        assert_eq!(expanded, Some(expected.to_string()));

        // Verify it actually works end-to-end
        let result = parse_and_roll(alias);
        assert!(result.is_ok());
    }
}

#[test]
fn test_exalted_double_success_validation() {
    // Invalid: double success < target
    assert_eq!(aliases::expand_alias("ex5ds6"), None); // 6 < 7 (invalid)

    // Valid cases
    assert!(aliases::expand_alias("ex5ds7").is_some()); // 7 = 7 (valid)
    assert!(aliases::expand_alias("ex5ds10").is_some()); // 10 > 7 (valid)
}

// ============================================================================
// PLOTWEAVER / COSMERE RPG
// ============================================================================

#[test]
fn test_plotweaver_plot_dice_mechanics() {
    // A plot die is a d6: 1 is a complication worth 2, 2 one worth 4, 3-4
    // blank and 5-6 an opportunity. The total is the complications' worth.
    let mut symbols_seen = std::collections::BTreeSet::new();

    for expression in ["dp", "4dp"] {
        for roll in roll_across_seeds(expression, 40) {
            let faces: Vec<(&str, i32)> = roll
                .individual_rolls
                .iter()
                .map(|&die| match die {
                    1 => ("C+2", 2),
                    2 => ("C+4", 4),
                    3 | 4 => ("_", 0),
                    5 | 6 => ("Opp", 0),
                    other => panic!("'{expression}' rolled {other} on a d6"),
                })
                .collect();

            let symbols = roll.plot_symbols.as_ref().expect("plot symbols");
            let expected: Vec<&str> = faces.iter().map(|(symbol, _)| *symbol).collect();
            assert_eq!(
                symbols, &expected,
                "'{expression}' rolled {:?}",
                roll.individual_rolls
            );
            assert_eq!(
                roll.total,
                faces.iter().map(|(_, worth)| worth).sum::<i32>(),
                "'{expression}' symbols {symbols:?}"
            );
            symbols_seen.extend(expected);
        }
    }

    assert_eq!(symbols_seen.len(), 4, "the sweep should show every symbol");
}

#[test]
fn test_plotweaver_alias_expansion() {
    // dp expands to 1d6 plot
    assert_eq!(aliases::expand_alias("dp"), Some("1d6 plot".to_string()));
    // Ndp expands to Nd6 plot
    assert_eq!(aliases::expand_alias("3dp"), Some("3d6 plot".to_string()));
    assert_eq!(aliases::expand_alias("10dp"), Some("10d6 plot".to_string()));
}

// ============================================================================
// OPEN LEGEND RPG
// ============================================================================

#[test]
fn test_open_legend_alias_expansion() {
    // SRD Attribute Overview table: score → attribute dice, all exploding
    let attribute_scores = vec![
        ("ol0", "1d20 ie20"),
        ("ol1", "1d20 ie20 + 1d4 ie4"),
        ("ol2", "1d20 ie20 + 1d6 ie6"),
        ("ol3", "1d20 ie20 + 1d8 ie8"),
        ("ol4", "1d20 ie20 + 1d10 ie10"),
        ("ol5", "1d20 ie20 + 2d6 ie6"),
        ("ol6", "1d20 ie20 + 2d8 ie8"),
        ("ol7", "1d20 ie20 + 2d10 ie10"),
        ("ol8", "1d20 ie20 + 3d8 ie8"),
        ("ol9", "1d20 ie20 + 3d10 ie10"),
        ("ol10", "1d20 ie20 + 4d8 ie8"),
    ];

    for (alias, expected) in attribute_scores {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Open Legend '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // Advantage/disadvantage attach to the attribute dice, not the d20
    let advantage_cases = vec![
        ("ol5a1", "1d20 ie20 + 2d6 ie6 adv1"),
        ("ol5a2", "1d20 ie20 + 2d6 ie6 adv2"),
        ("ol5d1", "1d20 ie20 + 2d6 ie6 dis1"),
        ("ol3d2", "1d20 ie20 + 1d8 ie8 dis2"),
        ("ol10a3", "1d20 ie20 + 4d8 ie8 adv3"),
    ];

    for (alias, expected) in advantage_cases {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Open Legend '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // With no attribute dice the d20 itself gets advantage, capped at level 1
    // (SRD: "Advantage and Disadvantage Without Attribute Dice")
    let zero_attribute_cases = vec![
        ("ol0a1", "1d20 ie20 adv1"),
        ("ol0a4", "1d20 ie20 adv1"),
        ("ol0d1", "1d20 ie20 dis1"),
        ("ol0d9", "1d20 ie20 dis1"),
    ];

    for (alias, expected) in zero_attribute_cases {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Open Legend '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // Scores outside 0-10 are not Open Legend aliases
    for invalid in ["ol11", "ol99", "ol", "ol5a", "ol5x1"] {
        assert_eq!(
            aliases::expand_alias(invalid),
            None,
            "'{invalid}' should not expand as an Open Legend alias"
        );
    }
}

// Dice dropped by an added dice group (`+ 2d6 ie6 adv1`) are recorded on that
// group rather than on the top-level result, so count both.
fn total_dropped_dice(result: &dicemaiden_rs::dice::RollResult) -> usize {
    result.dropped_rolls.len()
        + result
            .dice_groups
            .iter()
            .map(|group| group.dropped_rolls.len())
            .sum::<usize>()
}

#[test]
fn test_open_legend_roll_results() {
    // The total is every die kept: the d20 and the attribute dice, explosions
    // included. Advantage rolls one extra attribute die per level and discards
    // the lowest, disadvantage the highest. (alias, attribute dice discarded)
    for (alias, discarded) in [("ol5", 0), ("ol5a1", 1), ("ol7d2", 2)] {
        for roll in roll_across_seeds(alias, 50) {
            assert_eq!(
                roll.total,
                roll.kept_rolls.iter().sum::<i32>(),
                "'{alias}' total should be every die kept: {:?}",
                roll.kept_rolls
            );
            assert_eq!(
                total_dropped_dice(&roll),
                discarded,
                "'{alias}' should discard {discarded} dice"
            );
        }
    }
}

#[test]
fn test_advantage_disadvantage_drops_before_exploding() {
    // The `ul` flag keeps dice in roll order, so individual_rolls[0] is the
    // surviving die from the initial pool and everything after it came from
    // explosions. This is the mechanic requested in issue #148: the drop is
    // resolved against the initial pool only.
    let mut surviving_sixes = 0;

    for result in &roll_across_seeds("ul 1d6 ie6 adv1", 500) {
        assert_eq!(
            result.dropped_rolls.len(),
            1,
            "adv1 should drop exactly one die"
        );

        let survivor = result.individual_rolls[0];
        assert!(
            result.dropped_rolls[0] <= survivor,
            "advantage must drop the lowest die of the initial pool: dropped {} but kept {}",
            result.dropped_rolls[0],
            survivor
        );

        // A surviving max roll still explodes — the drop happens first
        if survivor == 6 {
            surviving_sixes += 1;
            assert!(
                result.individual_rolls.len() > 1,
                "a surviving 6 must explode after the drop"
            );
        }

        // Exploded dice are exempt from the drop, so a low explosion result
        // never displaces the die that was already discarded
        assert!(
            result.individual_rolls.len() == 1 || result.individual_rolls[0] == 6,
            "only a max roll should produce extra dice"
        );
    }

    for result in &roll_across_seeds("ul 1d6 ie6 dis1", 500) {
        assert_eq!(
            result.dropped_rolls.len(),
            1,
            "dis1 should drop exactly one die"
        );

        let survivor = result.individual_rolls[0];
        assert!(
            result.dropped_rolls[0] >= survivor,
            "disadvantage must drop the highest die of the initial pool: dropped {} but kept {}",
            result.dropped_rolls[0],
            survivor
        );

        if survivor == 6 {
            surviving_sixes += 1;
            assert!(
                result.individual_rolls.len() > 1,
                "a surviving 6 must explode even though the highest die was dropped"
            );
        }
    }

    assert!(
        surviving_sixes > 0,
        "the sweep should include a surviving 6"
    );
}

#[test]
fn test_advantage_disadvantage_pool_size() {
    // Every level adds one die to the initial pool and discards one
    let pool_cases = vec![
        ("3d6 adv1", 3, 1),
        ("3d6 adv3", 3, 3),
        ("3d6 dis1", 3, 1),
        ("2d10 dis4", 2, 4),
        ("1d20 adv1", 1, 1),
    ];

    for (expression, expected_kept, expected_dropped) in pool_cases {
        let result = assert_kept_and_dropped(expression, expected_kept, expected_dropped);
        assert_eq!(
            result.total,
            result.individual_rolls.iter().sum::<i32>(),
            "'{expression}' total should only count kept dice"
        );
    }
}

#[test]
fn test_advantage_disadvantage_cancel_out() {
    // SRD: "find the difference between the two values"
    let netting_cases = vec![
        ("3d6 adv1 dis1", 3, 0),
        ("3d6 adv2 dis1", 3, 1),
        ("3d6 adv1 dis3", 3, 2),
        ("3d6 adv0", 3, 0),
        ("3d6 dis0", 3, 0),
    ];

    for (expression, expected_kept, expected_dropped) in netting_cases {
        assert_kept_and_dropped(expression, expected_kept, expected_dropped);
    }
}

#[test]
fn test_advantage_disadvantage_with_other_modifiers() {
    // Combines with math, comments, labels, flags and roll sets
    for expression in [
        "2d6 ie6 adv1 + 5",
        "2d6 adv1 - 2",
        "4d6 dis2 * 2",
        "2d6 ie6 adv1 ! Open Legend attack",
        "(Attack) 1d20 ie20 + 2d6 ie6 adv1",
        "s 2d6 adv1",
        "p 2d6 dis1",
        "ul 2d6 adv1",
        "1d20 ie20 + 2d6 ie6 adv1 ; 1d20 ie20 + 1d8 ie8 dis1",
    ] {
        assert_valid(expression);
    }

    // Comment survives the modifier
    let results = parse_and_roll("2d6 ie6 adv1 ! Open Legend attack").expect("should roll");
    assert_eq!(
        results[0].comment,
        Some("Open Legend attack".to_string()),
        "comment should be preserved alongside adv1"
    );

    // Roll sets
    let results = parse_and_roll("3 ol5a1").expect("roll sets should work");
    assert_eq!(results.len(), 3, "should produce 3 sets");
    for (index, result) in results.iter().enumerate() {
        assert_eq!(result.label, Some(format!("Set {}", index + 1)));
    }

    // Keep/drop still run after explosions, unchanged by this feature
    let results = parse_and_roll("2d6 ie6 adv1 k1").expect("should roll");
    assert_eq!(
        results[0].individual_rolls.len(),
        1,
        "k1 should still keep exactly one die after exploding"
    );
}

#[test]
fn test_open_legend_doesnt_break_existing_syntax() {
    // `adv`/`dis` sit next to the d-prefixed and e-prefixed tokens; the snapshot
    // corpus pins that those still parse as before. Drop after explode is still
    // the behaviour for d#/k#.
    let results = parse_and_roll("2d6 ie6 d1").expect("should roll");
    assert_eq!(
        results[0].dropped_rolls.len(),
        1,
        "d1 should still drop exactly one die"
    );
}

// ============================================================================
// ESSENCE20 (Renegade Game Studios)
// ============================================================================

/// Every die rolled for the skill portion of an Essence20 test: the rank that
/// was kept plus, for a specialization, the lower ranks that lost.
fn essence20_skill_dice(result: &dicemaiden_rs::dice::RollResult) -> Vec<i32> {
    let skill_group = result
        .dice_groups
        .get(1)
        .expect("Essence20 rolls add a skill dice group after the d20");

    let mut dice = skill_group.rolls.clone();
    dice.extend(skill_group.dropped_rolls.iter().copied());
    dice
}

fn essence20_has_note(result: &dicemaiden_rs::dice::RollResult, needle: &str) -> bool {
    result.notes.iter().any(|note| note.contains(needle))
}

#[test]
fn test_essence20_alias_expansion() {
    // The skill die ladder: d2 → d4 → d6 → d8 → d10 → d12 → 2d8 → 3d6.
    // The rank number, not the dice notation, is carried into the modifier.
    let ranks = vec![
        ("ess1d2", "1d20 ess1"),
        ("ess1d4", "1d20 ess2"),
        ("ess1d6", "1d20 ess3"),
        ("ess1d8", "1d20 ess4"),
        ("ess1d10", "1d20 ess5"),
        ("ess1d12", "1d20 ess6"),
        ("ess2d8", "1d20 ess7"),
        ("ess3d6", "1d20 ess8"),
        // The dice count may be omitted for single-die ranks
        ("essd8", "1d20 ess4"),
        ("essd12", "1d20 ess6"),
    ];

    for (alias, expected) in ranks {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Essence20 '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // Specializations roll the whole ladder up to the character's rank
    let specializations = vec![
        ("ess1d2s", "1d20 esss1"),
        ("ess1d8s", "1d20 esss4"),
        ("ess2d8s", "1d20 esss7"),
        ("ess3d6s", "1d20 esss8"),
    ];

    for (alias, expected) in specializations {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Essence20 '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // Edge rolls 2d20 and keeps the higher, Snag keeps the lower
    let edge_and_snag = vec![
        ("+ess1d8", "2d20 k1 ess4"),
        ("-ess1d8", "2d20 kl1 ess4"),
        ("+ess3d6s", "2d20 k1 esss8"),
        ("-ess1d10s", "2d20 kl1 esss5"),
    ];

    for (alias, expected) in edge_and_snag {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Essence20 '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // Flat modifiers ride along with the alias
    let with_modifiers = vec![
        ("ess1d8+3", "1d20 ess4 +3"),
        ("ess1d8 + 3", "1d20 ess4 +3"),
        ("ess1d8s-2", "1d20 esss4 -2"),
        ("+ess2d8 + 1", "2d20 k1 ess7 +1"),
    ];

    for (alias, expected) in with_modifiers {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Essence20 '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // Dice that are not on the skill ladder are not Essence20 aliases
    for invalid in [
        "ess1d20", "ess1d3", "ess2d6", "ess3d8", "ess2d10", "ess", "essd", "ess1d8x",
    ] {
        assert_eq!(
            aliases::expand_alias(invalid),
            None,
            "'{invalid}' should not expand as an Essence20 alias"
        );
    }

    // Rank numbers outside the ladder are rejected by the modifier parser
    for invalid in ["1d20 ess0", "1d20 ess9", "1d20 esss0", "1d20 esss9"] {
        assert_invalid(invalid);
    }
}

#[test]
fn test_essence20_skill_dice_added_to_d20() {
    // (alias, dice rolled for the skill portion, highest possible skill result)
    let cases = vec![
        ("ess1d2", 1, 2),
        ("ess1d8", 1, 8),
        ("ess2d8", 2, 16),
        ("ess3d6", 3, 18),
        // A specialization rolls its own rank and every rank below it
        ("ess1d2s", 1, 2),
        ("ess1d4s", 2, 4),
        ("ess1d8s", 4, 8),
        ("ess1d12s", 6, 12),
        ("ess2d8s", 8, 16),
        ("ess3d6s", 11, 18),
    ];

    for (alias, expected_dice, max_skill_result) in cases {
        for result in &roll_across_seeds(alias, 50) {
            let skill_dice = essence20_skill_dice(result);
            assert_eq!(
                skill_dice.len(),
                expected_dice,
                "'{alias}' should roll {expected_dice} skill dice, got {skill_dice:?}"
            );

            // Exactly one rank counts; the rest are discarded
            let kept: i32 = result.dice_groups[1].rolls.iter().sum();
            let d20: i32 = result.kept_rolls.iter().sum();
            assert_eq!(
                result.total,
                d20 + kept,
                "'{alias}' total should be the d20 plus the kept skill rank"
            );
            assert!(
                (1..=max_skill_result).contains(&kept),
                "'{alias}' kept skill result {kept} out of range 1..={max_skill_result}"
            );

            // No discarded die can beat the rank that was kept
            for discarded in &result.dice_groups[1].dropped_rolls {
                assert!(
                    *discarded <= kept,
                    "'{alias}' discarded {discarded} but kept only {kept}"
                );
            }
        }
    }
}

#[test]
fn test_essence20_critical_success_notes() {
    // Renegade counts a maximum on *any* skill die as a critical success — the
    // d2 included, and the multi-die ranks only when every die shows its max.
    let single_rank_cases = vec![
        ("ess1d2", 2),
        ("ess1d4", 4),
        ("ess1d8", 8),
        ("ess2d8", 16),
        ("ess3d6", 18),
    ];

    for (alias, rank_maximum) in single_rank_cases {
        let mut saw_critical = false;

        for result in &roll_across_seeds(alias, 400) {
            let rank_total: i32 = essence20_skill_dice(result).iter().sum();
            assert_eq!(
                essence20_has_note(result, "CRITICAL SUCCESS"),
                rank_total == rank_maximum,
                "'{alias}' crits exactly when the rank totals {rank_maximum}, got {rank_total}"
            );
            saw_critical |= rank_total == rank_maximum;
        }

        assert!(
            saw_critical,
            "400 seeds of '{alias}' should include a critical"
        );
    }

    // A specialization crits off any rank on the ladder, including one that
    // lost. With `ess1d4s` (d4 + d2) a 4 can only have come from the d4, so the
    // crit must be reported and must name that die.
    let mut saw_d4_maximum = false;

    for result in &roll_across_seeds("ess1d4s", 300) {
        if essence20_skill_dice(result).contains(&4) {
            saw_d4_maximum = true;
            assert!(
                essence20_has_note(result, "Maximum rolled on d4"),
                "a d4 showing its maximum is a critical success even when discarded: {:?}",
                result.notes
            );
        }
    }
    assert!(saw_d4_maximum, "the sweep should include a d4 showing 4");

    // A natural 20 on the d20 is called out separately from a skill die crit
    let mut saw_natural_20 = false;

    for result in &roll_across_seeds("ess1d8", 200) {
        assert_eq!(
            essence20_has_note(result, "Natural 20"),
            result.kept_rolls.contains(&20),
            "the natural 20 note must track the kept d20"
        );
        saw_natural_20 |= result.kept_rolls.contains(&20);
    }
    assert!(saw_natural_20, "the sweep should include a natural 20");
}

#[test]
fn test_essence20_edge_and_snag() {
    for result in &roll_across_seeds("+ess1d8", 100) {
        assert_eq!(result.dropped_rolls.len(), 1, "Edge drops the lower d20");
        assert!(
            result.kept_rolls[0] >= result.dropped_rolls[0],
            "Edge keeps the higher d20"
        );
    }

    for result in &roll_across_seeds("-ess1d8", 100) {
        assert_eq!(result.dropped_rolls.len(), 1, "Snag drops the higher d20");
        assert!(
            result.kept_rolls[0] <= result.dropped_rolls[0],
            "Snag keeps the lower d20"
        );
    }
}

#[test]
fn test_essence20_with_comments_sets_and_flags() {
    // Comments
    let results = parse_and_roll("ess1d8 ! Athletics").expect("comment should parse");
    assert_eq!(results[0].comment, Some("Athletics".to_string()));

    let results = parse_and_roll("ess1d8s ! Swimming").expect("comment should parse");
    assert_eq!(results[0].comment, Some("Swimming".to_string()));

    // Roll sets
    let results = parse_and_roll("3 ess1d8").expect("roll set should parse");
    assert_eq!(results.len(), 3, "3 ess1d8 should produce three rolls");
    for result in &results {
        assert_eq!(essence20_skill_dice(result).len(), 1);
    }

    let results = parse_and_roll("2 ess1d8s ! Stealth").expect("roll set should parse");
    assert_eq!(results.len(), 2);
    for result in &results {
        assert_eq!(essence20_skill_dice(result).len(), 4);
    }

    // Flags
    let results = parse_and_roll("p ess1d8").expect("private flag should parse");
    assert!(results[0].private, "p flag should carry through the alias");

    let results = parse_and_roll("s ess2d8s").expect("simple flag should parse");
    assert!(results[0].simple, "s flag should carry through the alias");

    // Flat modifiers reach the total
    for result in &roll_across_seeds("ess1d8 + 3", 50) {
        let kept: i32 = result.dice_groups[1].rolls.iter().sum();
        let d20: i32 = result.kept_rolls.iter().sum();
        assert_eq!(result.total, d20 + kept + 3, "+3 should be added once");
    }
}

#[test]
fn test_essence20_doesnt_break_existing_syntax() {
    // `ess` sits in front of the single-character explode prefix and next to
    // the `ex`/`ed` aliases; the snapshot corpus pins how those parse. Exalted
    // still expands to its own syntax, not an Essence20 skill die.
    assert_eq!(
        aliases::expand_alias("ex5"),
        Some("5d10 t7 t10".to_string())
    );
}

// ============================================================================
// THE DARKEST HOUSE (MONTE COOK GAMES) TESTS
// ============================================================================

/// The House Die value recorded in the roll's notes.
fn darkest_house_die(result: &dicemaiden_rs::dice::RollResult) -> i32 {
    let note = result
        .notes
        .iter()
        .find(|note| note.starts_with("House Die: ["))
        .expect("every action roll should record a House Die");

    let start = note.find('[').expect("House Die note should have a value") + 1;
    let end = note.find(']').expect("House Die note should have a value");
    note[start..end]
        .parse()
        .expect("House Die note should hold a number")
}

fn darkest_house_acts(result: &dicemaiden_rs::dice::RollResult) -> bool {
    result
        .notes
        .iter()
        .any(|note| note.contains("The House acts"))
}

#[test]
fn test_darkest_house_alias_expansion() {
    // A check is 2d6 + Rating; a Boon rolls a third die and discards the
    // lowest, a Bane discards the highest, and `c` calls upon the house.
    let cases = vec![
        ("tdh4", "2d6 tdh + 4"),
        ("tdh0", "2d6 tdh"),
        ("tdh10", "2d6 tdh + 10"),
        ("tdh4b", "2d6 adv1 tdh + 4"),
        ("tdh4n", "2d6 dis1 tdh + 4"),
        ("tdh4c", "2d6 tdhc + 4"),
        ("tdh4bc", "2d6 adv1 tdhc + 4"),
        ("tdh4nc", "2d6 dis1 tdhc + 4"),
        // Proficiency and other flat modifiers fold into the Rating
        ("tdh4+1", "2d6 tdh + 5"),
        ("tdh4 +1", "2d6 tdh + 5"),
        ("tdh4 + 1", "2d6 tdh + 5"),
        ("tdh4b + 1", "2d6 adv1 tdh + 5"),
        ("tdh4 -1", "2d6 tdh + 3"),
        ("tdh3 - 5", "2d6 tdh - 2"),
        ("tdh3 - 3", "2d6 tdh"),
    ];

    for (alias, expected) in cases {
        assert_eq!(
            aliases::expand_alias(alias),
            Some(expected.to_string()),
            "Darkest House '{alias}' should expand to '{expected}'"
        );
        assert_valid(alias);
    }

    // Malformed Darkest House aliases are not aliases at all
    for invalid in [
        "tdh", "tdhb", "tdhc", "tdh4x", "tdhc4", "tdh4cb", "tdh4bn", "tdh-4",
    ] {
        assert_eq!(
            aliases::expand_alias(invalid),
            None,
            "'{invalid}' should not expand as a Darkest House alias"
        );
    }
}

#[test]
fn test_darkest_house_die_does_not_affect_the_total() {
    // "The House Die has no effect on success or failure" - the total is the
    // two action dice plus the Rating, never the House Die.
    for alias in ["tdh4", "tdh4b", "tdh4n"] {
        for result in &roll_across_seeds(alias, 40) {
            let action_total: i32 = result.kept_rolls.iter().sum();
            assert_eq!(
                result.total,
                action_total + 4,
                "'{alias}' total should be the action dice plus the Rating"
            );

            let house_die = darkest_house_die(result);
            assert!(
                (1..=6).contains(&house_die),
                "House Die should be a d6, got {house_die}"
            );
            assert_eq!(
                result.kept_rolls.len(),
                2,
                "'{alias}' should resolve on exactly two action dice"
            );
        }
    }
}

#[test]
fn test_darkest_house_boon_and_bane() {
    // A Boon rolls an additional d6 and discards the lowest die; a Bane
    // discards the highest.  Never more than three action dice.
    for result in &roll_across_seeds("tdh4b", 40) {
        assert_eq!(result.dropped_rolls.len(), 1, "a Boon discards one die");
        let lowest_kept = *result.kept_rolls.iter().min().expect("kept dice");
        assert!(
            result.dropped_rolls[0] <= lowest_kept,
            "a Boon should discard the lowest die: kept {:?}, dropped {:?}",
            result.kept_rolls,
            result.dropped_rolls
        );
    }

    for result in &roll_across_seeds("tdh4n", 40) {
        assert_eq!(result.dropped_rolls.len(), 1, "a Bane discards one die");
        let highest_kept = *result.kept_rolls.iter().max().expect("kept dice");
        assert!(
            result.dropped_rolls[0] >= highest_kept,
            "a Bane should discard the highest die: kept {:?}, dropped {:?}",
            result.kept_rolls,
            result.dropped_rolls
        );
    }
}

#[test]
fn test_darkest_house_acts_when_house_die_is_higher() {
    // The house acts when the House Die is higher than either die used for the
    // action — that is, when it is the highest die on the table.  A tie is not
    // "higher", so the house waits.
    let mut saw_acts = false;
    let mut saw_waits = false;
    let mut saw_tie = false;

    for alias in ["tdh4", "tdh4b", "tdh4n"] {
        for result in &roll_across_seeds(alias, 120) {
            let house_die = darkest_house_die(result);
            let highest_action_die = *result.kept_rolls.iter().max().expect("action dice");

            assert_eq!(
                darkest_house_acts(result),
                house_die > highest_action_die,
                "'{alias}': House Die {house_die} against action dice {:?}",
                result.kept_rolls
            );

            // The discarded Boon/Bane die is not one of the dice used, so it
            // never decides whether the house acts
            if house_die > highest_action_die {
                saw_acts = true;
            } else {
                saw_waits = true;
            }
            if house_die == highest_action_die {
                saw_tie = true;
            }
        }
    }

    assert!(saw_acts, "the house should sometimes act");
    assert!(saw_waits, "the house should sometimes wait");
    assert!(saw_tie, "ties should occur and leave the house waiting");
}

#[test]
fn test_darkest_house_calling_upon_the_house() {
    // Calling upon the house adds the House Die to the result; the house then
    // acts automatically and the character gains a Doom.
    for result in &roll_across_seeds("tdh4c", 60) {
        let action_total: i32 = result.kept_rolls.iter().sum();
        let house_die = darkest_house_die(result);

        assert_eq!(
            result.total,
            action_total + 4 + house_die,
            "the called-upon House Die should be added to the total"
        );
        assert!(
            darkest_house_acts(result),
            "calling upon the house always makes the house act"
        );
        assert!(
            result.notes.iter().any(|note| note.contains("1 Doom")),
            "calling upon the house should record the Doom"
        );
    }
}

#[test]
fn test_darkest_house_damage_rolls_have_no_house_die() {
    // Wound Rating = 1d6 + attack Rating - defense Rating, and the House Die
    // is never rolled for damage.  This is plain dice syntax, with `adv1` /
    // `dis1` covering a Boon or Bane on the damage die.
    for expression in ["1d6 + 4 - 2", "1d6 adv1 + 4 - 2", "1d6 dis1 + 4 - 2"] {
        let results = parse_and_roll(expression).expect("damage roll should parse");
        let result = &results[0];

        assert!(
            !result
                .notes
                .iter()
                .any(|note| note.starts_with("House Die: [")),
            "'{expression}' is a damage roll and must not roll the House Die"
        );

        let dice_total: i32 = result.kept_rolls.iter().sum();
        assert_eq!(result.total, dice_total + 2);
    }
}

#[test]
fn test_darkest_house_with_comments_sets_and_flags() {
    // Comments
    let results = parse_and_roll("tdh4 ! Pick the lock").expect("comment should parse");
    assert_eq!(results[0].comment, Some("Pick the lock".to_string()));

    let results = parse_and_roll("tdh4bc ! Desperate").expect("comment should parse");
    assert_eq!(results[0].comment, Some("Desperate".to_string()));

    // Roll sets - each check rolls its own House Die
    let results = parse_and_roll("3 tdh4").expect("roll set should parse");
    assert_eq!(results.len(), 3, "3 tdh4 should produce three rolls");
    for result in &results {
        assert!((1..=6).contains(&darkest_house_die(result)));
    }

    let results = parse_and_roll("2 tdh4n ! Fog").expect("roll set should parse");
    assert_eq!(results.len(), 2);
    for result in &results {
        assert_eq!(result.dropped_rolls.len(), 1);
    }

    // Flags
    let results = parse_and_roll("p tdh4").expect("private flag should parse");
    assert!(results[0].private, "p flag should carry through the alias");

    let results = parse_and_roll("s tdh4b").expect("simple flag should parse");
    assert!(results[0].simple, "s flag should carry through the alias");

    // Boundary ratings
    for alias in ["tdh0", "tdh1", "tdh10", "tdh99"] {
        assert_valid(alias);
    }
}

#[test]
fn test_darkest_house_doesnt_break_existing_syntax() {
    // `tdh` is matched ahead of the target and drop prefixes; the snapshot
    // corpus pins how those parse. Dark Heresy still expands to its own
    // syntax, not a Darkest House check.
    assert_eq!(
        aliases::expand_alias("dh"),
        Some("1d10 ie10 dh".to_string())
    );
}
