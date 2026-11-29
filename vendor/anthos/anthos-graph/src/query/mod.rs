//! Logseq simple-query DSL, index-planned evaluator, and watch-key-indexed live queries.

pub mod ast;
pub mod deps;
pub mod eval;
pub mod lex;
pub mod live;
mod predicates;

pub use ast::{
    parse_query, simplify_query, BuiltinTsProp, DateBound, PropFilter, Query, RefSpec, SortDir,
};
pub use deps::{affected_keys, watch_keys, WatchKey};
pub use eval::QueryCtx;
pub use live::{LiveQueries, LiveQueryId};
