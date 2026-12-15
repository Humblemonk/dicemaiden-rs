// tests/property_tests.rs - Rules every roll must follow, checked on the whole corpus
//
// The snapshots pin what each corpus line does; they cannot say what it should
// do. Most bugs found by hand in late 2026 broke a rule that holds for every
// roll: a `! comment` changed the roll or lost its case, a `;` part rolled
// differently from the same roll alone, glued math (`1d20+5`) differed from
// spaced math. Each rule below rewrites every corpus line one way and compares
// the two rolls from the same seed.
//
// Lines that break a rule today are listed in `property_gaps.snap`. Like
// `ignored_numbers.snap`, the file should only shrink: a new line is a roll
// your change broke, never a snapshot to regenerate. A removed line is a fixed
// gap *or* a probe that no longer rolls at all, so check which.

use dicemaiden_rs::{
    RollResult, commands::roll::roll_reply, dice::rng::create_seeded_rng, parse_and_roll_with_rng,
};

mod common;
use common::snapshot::{assert_snapshot, corpus};
use common::with_leading;

const SEED: u64 = 1;
const COMMENT: &str = "Hit The Orc";

type Roll = Result<Vec<RollResult>, String>;

fn roll(expression: &str) -> Roll {
    parse_and_roll_with_rng(expression, &mut create_seeded_rng(SEED)).map_err(|e| e.to_string())
}

/// What a user sees of a roll, minus the expression echo, which the rewrites
/// change on purpose. With `keep_text` false the label and comment go too, for
/// rules that rewrite those.
fn observed(results: &[RollResult], keep_text: bool) -> String {
    let mut results = results.to_vec();
    for result in &mut results {
        result.original_expression = None;
        if !keep_text {
            result.comment = None;
            result.suppress_comment = false;
            result.label = None;
        }
    }
    format!("{results:?}")
}

/// `None` if `rewritten` rolls as `original` does; otherwise why not. Errors
/// count as the same when their text matches ignoring case and spaces, since
/// some quote the input back.
fn same_roll(original: &Roll, rewritten: &Roll, keep_text: bool) -> Option<String> {
    let squeezed = |e: &str| e.replace(' ', "").to_lowercase();
    match (original, rewritten) {
        (Ok(a), Ok(b)) if observed(a, keep_text) == observed(b, keep_text) => None,
        (Ok(_), Ok(_)) => Some("rolls differently".into()),
        // Rewrites that add dice can push a roll near the limit over it
        (Ok(_), Err(e)) if e.starts_with("Too many dice") => None,
        (Ok(_), Err(e)) => Some(format!("now errors: {e}")),
        (Err(_), Ok(_)) => Some("now rolls, the original errors".into()),
        (Err(a), Err(b)) if squeezed(a) == squeezed(b) => None,
        (Err(a), Err(b)) => Some(format!("different error: {b} (was: {a})")),
    }
}

/// Text a rewrite must leave alone: a comment, a label, or a `;` part.
fn has_free_text(expression: &str) -> bool {
    expression.contains(['!', '(', ';'])
}

/// A `! comment` is shown as typed and never changes the roll.
fn comment(expression: &str, original: &Roll) -> Option<String> {
    if expression.contains('!') {
        return None;
    }
    let rewritten = roll(&format!("{expression} ! {COMMENT}"));
    if let Some(why) = same_roll(original, &rewritten, false) {
        return Some(why);
    }
    let reply = roll_reply(
        "Tester",
        expression,
        rewritten.as_deref().unwrap_or_default(),
    );
    (rewritten.is_ok() && !reply.contains(COMMENT)).then(|| "comment missing or recased".into())
}

/// Dice text is case-insensitive: `4D6 K3` is `4d6 k3`.
fn uppercase(expression: &str, original: &Roll) -> Option<String> {
    if has_free_text(expression) {
        return None;
    }
    same_roll(original, &roll(&expression.to_uppercase()), true)
}

/// Extra spaces between tokens change nothing.
fn extra_spaces(expression: &str, original: &Roll) -> Option<String> {
    if has_free_text(expression) {
        return None;
    }
    let spread = format!("  {}  ", expression.replace(' ', "   "));
    same_roll(original, &roll(&spread), true)
}

/// Math typed without spaces (`1d20+5`) rolls as spaced math (`1d20 + 5`).
fn glued_math(expression: &str, original: &Roll) -> Option<String> {
    if has_free_text(expression) {
        return None;
    }
    let glued = [" + ", " - ", " * ", " / "]
        .iter()
        .fold(expression.to_string(), |e, op| e.replace(op, op.trim()));
    (glued != expression)
        .then(|| same_roll(original, &roll(&glued), true))
        .flatten()
}

/// Math typed with spaces (`1d20 + 5`) rolls as glued math (`1d20+5`).
fn spaced_math(expression: &str, original: &Roll) -> Option<String> {
    if has_free_text(expression) {
        return None;
    }
    let chars: Vec<char> = expression.chars().collect();
    let mut spaced = String::new();
    for (i, &c) in chars.iter().enumerate() {
        let between_terms = i > 0
            && chars[i - 1].is_ascii_alphanumeric()
            && chars.get(i + 1).is_some_and(char::is_ascii_alphanumeric);
        if between_terms && "+-*/".contains(c) {
            spaced.push_str(&format!(" {c} "));
        } else {
            spaced.push(c);
        }
    }
    (spaced != expression)
        .then(|| same_roll(original, &roll(&spaced), true))
        .flatten()
}

/// Systems whose total is not the dice plus the math, so `+ 7` rightly moves it
/// by something else (roll_syntax.md): Hero System killing damage shows STUN,
/// BODY times a rolled multiplier; Mutants & Masterminds counts degrees from
/// the total; Warhammer Fantasy and The Black Eye show success levels.
const NOT_FLAT_TOTAL: [&str; 4] = ["hsk", "mnm", "wfrp", "tbe"];

/// Adding `+ 7` adds exactly 7: to the total, or to the success count of a
/// roll that counts successes. Rolls that ignore the number entirely are
/// `ignored_numbers.snap`'s business and are not repeated here.
fn adds_seven(expression: &str, original: &Roll) -> Option<String> {
    let Ok(single) = original else { return None };
    let lower = expression.to_lowercase();
    let not_flat = expression
        .split_whitespace()
        .any(|w| w.eq_ignore_ascii_case("nr"))
        || expression.contains('*')
        || NOT_FLAT_TOTAL.iter().any(|system| lower.contains(system));
    if single.len() != 1 || has_free_text(expression) || not_flat {
        return None;
    }
    let Ok(plus) = roll(&format!("{expression} + 7")) else {
        return None; // a refused number is an error the user sees, not a wrong result
    };
    let (before, after) = (&single[0], plus.first()?);
    let total = i64::from(after.total) - i64::from(before.total);
    let successes =
        i64::from(after.successes.unwrap_or(0)) - i64::from(before.successes.unwrap_or(0));
    match (total, successes) {
        (7, 0) | (_, 7) | (0, 0) => None,
        _ => Some(format!("total {total:+}, successes {successes:+}")),
    }
}

/// A `;` part rolls as it would alone: `X; 1d1` starts with the results of `X`.
fn semicolon_part(expression: &str, original: &Roll) -> Option<String> {
    if expression.contains([';', '!']) {
        return None;
    }
    let first_part = roll(&format!("{expression}; 1d1")).map(|mut results| {
        results.pop();
        results
    });
    same_roll(original, &first_part, false)
}

/// `3 X` rolls `X` three times, the first exactly as `X` alone would.
fn roll_set(expression: &str, original: &Roll) -> Option<String> {
    let Ok(single) = original else { return None };
    if single.len() != 1 || has_free_text(expression) {
        return None;
    }
    match roll(&with_leading(expression, "3 ")) {
        Err(e) if e.starts_with("Too many dice") => None,
        Err(e) => Some(format!("set errors: {e}")),
        Ok(set) if set.len() != 3 => Some(format!("set gives {} results", set.len())),
        Ok(set) => (observed(&set[..1], false) != observed(single, false))
            .then(|| "first set roll differs".into()),
    }
}

/// A rule: `None` if the corpus line follows it, otherwise why not.
type Rule = fn(&str, &Roll) -> Option<String>;

const RULES: [(&str, Rule); 8] = [
    ("comment", comment),
    ("uppercase", uppercase),
    ("extra_spaces", extra_spaces),
    ("glued_math", glued_math),
    ("spaced_math", spaced_math),
    ("adds_seven", adds_seven),
    ("semicolon_part", semicolon_part),
    ("roll_set", roll_set),
];

#[test]
fn property_gaps_snapshot_is_unchanged() {
    let mut lines = Vec::new();
    for expression in corpus() {
        let original = roll(&expression);
        for (rule, check) in RULES {
            if let Some(why) = check(&expression, &original) {
                lines.push(format!("{rule}\t{expression}\t{why}"));
            }
        }
    }
    lines.sort();
    assert_snapshot("property_gaps.snap", &format!("{}\n", lines.join("\n")));
}
