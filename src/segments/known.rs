//! The names that `segments` and `compact_segments` may list.
//!
//! It is apart from `mod.rs` because segments import from there, so naming
//! their constants in it would make a cycle.

use super::{
    branch_size, cache, cache_expiry, cycle_cost, flash, fusion, model, month_cost, pr, reasoning,
    session_cost, tokens, tool_overhead, total_tokens,
};

/// The `NAME` of every segment.
pub const NAMES: [&str; 14] = [
    tokens::NAME,
    session_cost::NAME,
    month_cost::NAME,
    cycle_cost::NAME,
    cache::NAME,
    reasoning::NAME,
    total_tokens::NAME,
    cache_expiry::NAME,
    model::NAME,
    fusion::NAME,
    pr::NAME,
    tool_overhead::NAME,
    flash::NAME,
    branch_size::NAME,
];
