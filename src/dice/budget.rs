//! Request-wide dice budget.
//!
//! The parser caps each dice term at [`super::MAX_DICE`], but a request can
//! repeat terms: up to 20 roll-set copies, four `;` parts, as many `+ 500d1000`
//! operands as fit in 1000 characters, and explosions that grow the pool while
//! it rolls (each stacked `e` re-explodes the dice earlier ones added, so the
//! pool doubles per `e`). Any of these let one `/roll` draw millions of dice,
//! which blocks the shard worker running it and can exhaust memory.
//!
//! [`charge`] counts every die a request draws and fails once the count passes
//! [`MAX_DICE_PER_REQUEST`]. Callers charge *before* drawing or pushing, so an
//! over-budget roll stops early instead of after allocating.
//!
//! The count lives in a thread-local rather than a parameter because dice are
//! drawn deep inside every system handler and in nested `+2d6` operands; a
//! parameter would have to thread through about fifteen signatures. Rolling is
//! synchronous (no `.await` between entry and return), so a thread-local scoped
//! by [`RequestScope`] is exactly one request.

use anyhow::{Result, anyhow};
use std::cell::Cell;

/// Most dice one request may draw, counting every term, roll-set copy, `;`
/// part, dice operand, explosion, implosion and reroll. At `MAX_SIDES` (1000)
/// it also bounds any sum of dice to 5×10⁷, well inside `i32`.
pub const MAX_DICE_PER_REQUEST: u64 = 50_000;

thread_local! {
    /// (open scopes, dice charged since the outermost scope opened)
    static BUDGET: Cell<(u32, u64)> = const { Cell::new((0, 0)) };
}

/// Marks one request. The outermost scope on a thread resets the count;
/// nested scopes (each `roll_dice_with_rng` call, including dice operands)
/// share it. Dropping the outermost scope ends the request.
pub(crate) struct RequestScope;

impl RequestScope {
    pub(crate) fn enter() -> Self {
        BUDGET.with(|budget| {
            let (depth, charged) = budget.get();
            budget.set((depth + 1, if depth == 0 { 0 } else { charged }));
        });
        RequestScope
    }
}

impl Drop for RequestScope {
    fn drop(&mut self) {
        BUDGET.with(|budget| {
            let (depth, charged) = budget.get();
            budget.set((depth.saturating_sub(1), charged));
        });
    }
}

/// Count `dice` more dice against the current request, failing once the
/// request would pass [`MAX_DICE_PER_REQUEST`].
pub(crate) fn charge(dice: u64) -> Result<()> {
    BUDGET.with(|budget| {
        let (depth, charged) = budget.get();
        let charged = charged.saturating_add(dice);
        budget.set((depth, charged));
        if charged > MAX_DICE_PER_REQUEST {
            Err(anyhow!(
                "Too many dice: one roll can use at most {MAX_DICE_PER_REQUEST} dice, counting roll sets, `;` parts and explosions"
            ))
        } else {
            Ok(())
        }
    })
}
