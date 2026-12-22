// tests/performance_tests.rs - Performance and Limit Tests
//
// This file contains tests for performance characteristics and boundary limits:
// - Explosion and reroll caps
// - Latency budgets for parsing and for the heaviest rolls
// - The regex-hoisting lint
//
// Hangs anywhere in the syntax are hunted by the on-demand fuzz test; these
// budgets guard the known worst cases on every run.

use dicemaiden_rs::{dice::budget::MAX_DICE_PER_REQUEST, parse_and_roll};
use std::time::Instant;

// ============================================================================
// EXPLOSION AND REROLL LIMITS
// ============================================================================

#[test]
fn test_explosion_limits() {
    // `ie1` on a d6 explodes on every face, so only the cap stops it: the
    // original die plus 100 explosions, and a note saying why it stopped
    for _ in 0..5 {
        let result = parse_and_roll("1d6 ie1").unwrap();
        assert_eq!(
            result[0].individual_rolls.len(),
            101,
            "Explosions should stop at the cap"
        );
        assert!(
            result[0]
                .notes
                .contains(&"Stopped after 100 explosions".to_string()),
            "Hitting the cap should say so: {:?}",
            result[0].notes
        );
    }
}

#[test]
fn test_reroll_limits() {
    // Test that rerolls have reasonable limits

    // This should always reroll but be limited
    for _ in 0..5 {
        let result = parse_and_roll("3d6 ir6").unwrap();
        assert_eq!(
            result[0].individual_rolls.len(),
            3,
            "Should always have 3 dice"
        );

        // Should complete in reasonable time (covered by performance tests)
        // The limit is internal to prevent infinite loops
    }
}

// ============================================================================
// MEMORY USAGE AND OPTIMIZATION
// ============================================================================

// ============================================================================
// DISCORD MESSAGE LENGTH HANDLING
// ============================================================================

// ============================================================================
// STRESS TESTS
// ============================================================================

// ============================================================================
// REGEX COMPILATION REGRESSION GUARDS
// ============================================================================
//
// Background: every regex in `parser.rs` was once compiled on each call rather
// than once at startup. Compilation costs ~35us against ~1us of matching, and
// the parser evaluates ~20 patterns per input token, so a 966-character roll
// spent ~165ms of pure CPU rebuilding the same automata. On the gateway runtime
// that starved Serenity's shard runners until their heartbeats failed and the
// shards entered a reconnect loop.
//
// The two guards below protect the fix from opposite directions: the lint
// catches a reintroduced `Regex::new` in a function body statically, and the
// budget test catches any other cause of a large parsing slowdown.

/// Best-of-N wall time in microseconds. Best-of is used rather than mean
/// because it is far more robust to scheduler noise on shared CI runners.
fn best_parse_micros(expression: &str, runs: usize) -> u128 {
    let mut best = u128::MAX;
    for _ in 0..runs {
        let start = Instant::now();
        let _ = parse_and_roll(expression);
        best = best.min(start.elapsed().as_micros());
    }
    best
}

/// Rejects `Regex::new` anywhere outside a `static` initialiser in `src/`.
///
/// Regexes must be hoisted into `static ... : Lazy<Regex>` (or
/// `Lazy<Vec<Regex>>`) so they compile once per process instead of once per
/// call. This is a static check, so unlike a timing test it cannot flake.
///
/// The rule is expressed as an allowlist — a regex is legal *only* inside a
/// `static` item — rather than as a denylist of `fn` bodies. A denylist has to
/// enumerate every construct that can hold code (`fn`, `impl`, `trait`, a
/// `const` initialiser, a macro body) and silently misses whatever it forgets.
#[test]
fn test_regexes_are_hoisted_to_statics() {
    let mut offenders: Vec<String> = Vec::new();

    for (path, source) in regex_sources() {
        // rustfmt guarantees top-level items begin at column 0, so a `static`
        // item runs from its own line until the next unindented line.
        let mut in_static_item = false;

        for (index, line) in source.lines().enumerate() {
            let starts_new_item = !line.is_empty() && !line.starts_with(char::is_whitespace);
            if starts_new_item {
                in_static_item = line.starts_with("static ") || line.starts_with("pub static ");
            }

            if !in_static_item && line.contains("Regex::new") {
                offenders.push(format!("  {}:{}: {}", path, index + 1, line.trim()));
            }
        }
    }

    assert!(
        offenders.is_empty(),
        "regexes must be compiled once, in a `static NAME: Lazy<Regex>`, not per call.\n\
         Offending lines:\n{}",
        offenders.join("\n")
    );
}

/// Every source file that constructs regexes. Add new ones here.
fn regex_sources() -> [(&'static str, &'static str); 4] {
    [
        ("dice/parser.rs", include_str!("../src/dice/parser.rs")),
        ("dice/aliases.rs", include_str!("../src/dice/aliases.rs")),
        ("dice/mod.rs", include_str!("../src/dice/mod.rs")),
        ("commands/roll.rs", include_str!("../src/commands/roll.rs")),
    ]
}

/// Rejects `\d` in `src/` regexes. The regex crate reads `\d` as any Unicode
/// digit, but Rust parses numbers from ASCII only: `４d6` matched the dice
/// pattern and failed as "Maximum 500 dice allowed", and `2hsn１` matched the
/// half-die pattern and rolled plain `2hsn`. Write `[0-9]`.
#[test]
fn test_regexes_match_ascii_digits_only() {
    let offenders: Vec<String> = regex_sources()
        .iter()
        .flat_map(|(path, source)| {
            source
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains(r"\d"))
                .map(move |(index, line)| format!("  {}:{}: {}", path, index + 1, line.trim()))
        })
        .collect();

    assert!(
        offenders.is_empty(),
        "write `[0-9]`, not `\\d`, which also matches non-ASCII digits.\n\
         Offending lines:\n{}",
        offenders.join("\n")
    );
}

/// Backstop for the lint: asserts parsing stays far below the latency that
/// caused the shard-starvation incident.
///
/// Budgets are deliberately loose. Measured worst case across a 797-expression
/// corpus is ~0.26ms, and the pre-fix worst case was ~18.8ms, so 5ms both
/// leaves ~19x headroom against CI noise and still fails loudly on a real
/// regression.
#[test]
fn test_parsing_stays_within_latency_budget() {
    const BUDGET_MICROS: u128 = 5_000;

    let cases = vec![
        ("1d20", "minimal roll"),
        ("4d6 k3", "common stat roll"),
        ("10d10 e10 k5 +3", "several modifiers"),
        ("10d6 ie6 k5 r1 t4 +5", "modifier-dense"),
        ("1d6 + 1d6 t4f1ie6 + 1d6 e6k1", "worst case in corpus"),
        ("4d6 k3 ; 4d6 k3 ; 4d6 k3", "semicolon-separated"),
        ("6 4d6 k3", "roll set"),
        ("4d6 k3 ! character generation", "with comment"),
    ];

    for (expression, description) in cases {
        let elapsed = best_parse_micros(expression, 20);
        assert!(
            elapsed <= BUDGET_MICROS,
            "parsing '{expression}' ({description}) took {elapsed}us, budget is {BUDGET_MICROS}us. \
             This usually means a regex is being compiled per call rather than in a Lazy static."
        );
    }
}

/// A roll that fails is parsed again by each hint. When an alias refusal ran the
/// hints too, one of these took 160ms in release (over 1s in debug).
///
/// Measured worst case in a debug build is ~0.3s, so 700ms catches the nesting.
#[test]
fn test_refused_rolls_stay_within_latency_budget() {
    const BUDGET_MICROS: u128 = 700_000;

    for words in [
        "conan tn12 f3 19 sp 4 c t 6 ",
        "conan tn 12 f 3 ",
        "wng dn 3 w 2 ",
        "wng w2 5 d6 dn3 ",
        "mm e2 t 3 ",
        "ess1d8 s ",
        "sw 8 ",
    ] {
        let expression = words.repeat(1000 / words.len());
        let start = Instant::now();
        assert!(parse_and_roll(&expression).is_err(), "{words} should fail");
        let elapsed = start.elapsed().as_micros();
        assert!(
            elapsed <= BUDGET_MICROS,
            "refusing '{words}' repeated took {elapsed}us, budget is {BUDGET_MICROS}us"
        );
    }
}

/// The heaviest rolls the syntax allows, which parse quickly but roll, explode
/// or format a lot. They answer the same Discord interaction, so they get a
/// budget too, looser than parsing's because they really do the work.
///
/// Measured worst case in a debug build is ~0.6ms (`20 50d6`), so 50ms leaves
/// ~80x headroom for CI noise while still catching a roll that loops.
#[test]
fn test_worst_case_rolls_stay_within_latency_budget() {
    const BUDGET_MICROS: u128 = 50_000;

    let cases = vec![
        ("500d1000", "most dice allowed"),
        ("20 50d6", "large roll set"),
        ("100d6 e6 ie k50 r1 t4 +10", "every modifier family"),
        ("1d6 ie1", "explodes until the cap"),
        ("50d6 k25 d10", "keep and drop on a big pool"),
        ("20d10 t1 f10 b1", "every die counted three ways"),
        ("5d10 f1 t6 c ie10 + 2", "cancel with explosions"),
        ("20 4wod8c", "roll set of cancel rolls"),
        ("alien10s10", "maximum Alien stress"),
        ("20 alien3s2", "roll set of Alien stress rolls"),
        ("4d6;3d8;2d10;1d20", "most semicolon rolls"),
    ];

    for (expression, description) in cases {
        let elapsed = best_parse_micros(expression, 5);
        assert!(
            elapsed <= BUDGET_MICROS,
            "rolling '{expression}' ({description}) took {elapsed}us, budget is {BUDGET_MICROS}us"
        );
    }
}

/// The most work one request can do: the full dice budget
/// (`MAX_DICE_PER_REQUEST`), reached through roll sets, dice operands and
/// stacked explosions. Each must roll, not error (an error returns early and
/// would time nothing), and the next die over the budget must be refused.
///
/// Measured ~50ms in a debug build and ~7ms in release, so 500ms catches a
/// roll that loops or a budget that stopped counting without flaking on CI.
/// Before the budget, `500d1` with 16 `e1`s took 3.4s in release.
#[test]
fn test_full_dice_budget_stays_within_latency_budget() {
    const BUDGET_MICROS: u128 = 500_000;
    assert_eq!(MAX_DICE_PER_REQUEST, 50_000, "update the cases below");

    let cases = vec![
        (
            "20 500d1000 + 500d1000 + 500d1000 + 500d1000 + 500d1000",
            "roll set of dice operands",
        ),
        (
            "20 500d1000 e1 + 500d1000 + 500d1000 + 500d1000",
            "roll set of explosions and operands",
        ),
        (
            "5 500d1 + 500d1 + 500d1 + 500d1 + 500d1; 5 500d1 + 500d1 + 500d1 + 500d1 + 500d1; \
             5 500d1 + 500d1 + 500d1 + 500d1 + 500d1; 5 500d1 + 500d1 + 500d1 + 500d1 + 500d1",
            "every semicolon part",
        ),
    ];

    for (expression, description) in cases {
        assert_rolls_within(expression, description, 3, BUDGET_MICROS);
        assert!(
            parse_and_roll(&format!("{expression} + 1d1")).is_err(),
            "'{expression} + 1d1' must go over the dice budget"
        );
    }
}

/// Keep/drop modifiers stacked to the input limit on a pool the dice budget
/// allows. Each one must cost one pass over the pool: searching the kept list
/// per die made `500d6 e1 e1 e1 e1 e1 e1 k31999 k31998 …` take 10s in release.
///
/// Measured after the fix: ~25ms in release, ~850ms in a debug build (325
/// stacked `d1`s, one pass each over 32,000 dice), and CI runners are slower
/// still. The quadratic version took 10s in release and minutes in debug, so
/// 1s in release and 10s in debug catch it without flaking on CI.
#[test]
fn test_stacked_keep_and_drop_stay_within_latency_budget() {
    let cases = vec![
        (
            stacked_to_input_limit(&|n| format!(" k{n}")),
            "stacked keep highest",
        ),
        (
            stacked_to_input_limit(&|n| format!(" kl{n}")),
            "stacked keep lowest",
        ),
        (
            stacked_to_input_limit(&|n| format!(" km{n}")),
            "stacked keep middle",
        ),
        (
            stacked_to_input_limit(&|_| " d1".to_string()),
            "stacked drop",
        ),
        (format!("{STACKING_POOL} d31998"), "drop all but two"),
        // Glued drops cost 2 bytes each, and a roll set triples the pool: one
        // pass per `d1` took ~70 ms in release before a run of drops became
        // one pass.
        (
            format!("3 500d6e1e1e1e1e1{}", "d1".repeat(490)),
            "glued drops on a roll set",
        ),
    ];

    for (expression, description) in &cases {
        assert_rolls_within(expression, description, 1, STACKED_BUDGET_MICROS);
    }
}

/// Game-system tokens that read the whole pool, stacked to the input limit.
/// Stacked `gb` wrote a note listing every die once per token: ~93 MB of notes
/// and 0.56s of CPU in release for one roll. Stacked `df` and `plot` rebuilt
/// the pool's symbols per token (0.1-0.2s in release). Those are refused after
/// the first; the rest cost one cheap pass each (at most ~0.16s in a debug
/// build, for `b`).
///
/// The notes cap is the deterministic guard: one `gb` on this pool writes
/// ~290 KB, and a token that writes a pool-sized note per occurrence passes
/// 1 MB long before it passes the time budget.
#[test]
fn test_stacked_system_tokens_stay_within_budget() {
    const MAX_NOTES_BYTES: usize = 1_000_000;

    // A game-system token may be written once (a second was ignored), `dh`
    // needs the exploding d10s its alias writes, and `c` a failure count. Only
    // counts add up when stacked.
    let refused = [
        "gb", "gbs", "df", "fudge", "plot", "dh", "c", "hsn", "hsh", "alien", "aliens1", "fitd",
        "tdh", "tdhc", "cs1", "ess1", "esss1", "tn12", "wng", "wngdn2",
    ];
    let rolled = ["t4", "tl4", "t4ds6", "tl4ds1", "f1", "b1", "b"];

    for token in refused {
        let expression = stacked_to_input_limit(&|_| format!(" {token}"));
        assert!(
            parse_and_roll(&expression).is_err(),
            "stacked `{token}` must be refused"
        );
    }
    for token in rolled {
        let expression = stacked_to_input_limit(&|_| format!(" {token}"));
        let description = format!("stacked `{token}`");
        assert_rolls_within(&expression, &description, 1, STACKED_BUDGET_MICROS);
        let notes_bytes: usize = parse_and_roll(&expression)
            .unwrap()
            .iter()
            .flat_map(|result| &result.notes)
            .map(String::len)
            .sum();
        assert!(
            notes_bytes <= MAX_NOTES_BYTES,
            "{description} wrote {notes_bytes} bytes of notes, cap is {MAX_NOTES_BYTES}"
        );
    }
}

/// Discord's input limit for one `/roll`.
const MAX_INPUT_LENGTH: usize = 1000;
/// 32,000 dice: 500d6 doubled six times by `e1`
const STACKING_POOL: &str = "500d6 e1 e1 e1 e1 e1 e1";
/// One pass per stacked modifier over 32,000 dice; see the keep/drop test.
const STACKED_BUDGET_MICROS: u128 = if cfg!(debug_assertions) {
    10_000_000
} else {
    1_000_000
};

/// `STACKING_POOL` with `token(n)` appended for n counting down from 31999
/// until the input is full.
fn stacked_to_input_limit(token: &dyn Fn(usize) -> String) -> String {
    let mut expression = STACKING_POOL.to_string();
    for n in (1..32_000).rev() {
        let next = token(n);
        if expression.len() + next.len() > MAX_INPUT_LENGTH {
            break;
        }
        expression.push_str(&next);
    }
    expression
}

/// Roll `expression`, which must succeed (an error returns early and would time
/// nothing), and assert its best time over `runs` is within `budget_micros`.
fn assert_rolls_within(expression: &str, description: &str, runs: usize, budget_micros: u128) {
    assert!(
        parse_and_roll(expression).is_ok(),
        "'{expression}' ({description}) must roll"
    );
    let elapsed = best_parse_micros(expression, runs);
    assert!(
        elapsed <= budget_micros,
        "rolling '{expression}' ({description}) took {elapsed}us, budget is {budget_micros}us"
    );
}
