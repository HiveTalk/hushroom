//! Zero-allocation KMP exact matcher and DP line-alignment fuzzy matcher (`anthos-buffer::fuzzy_edit`).

use std::ops::Range;

use crate::code_buffer::{BufferSnapshot, EditMatchError, Point, ToOffset};

pub(super) const MAX_EXACT_MATCHES: usize = 2;
const REPLACEMENT_COST: u32 = 1;
const INSERTION_COST: u32 = 3;
const DELETION_COST: u32 = 10;
const MIN_MATCHED_RATIO: f32 = 0.80;
const LINE_HINT_TOLERANCE: u32 = 200;
const MAX_DP_CELLS: usize = 2_000_000;

const DIR_STOP: u8 = 0;
const DIR_DIAG: u8 = 1;
const DIR_DEL_QUERY: u8 = 2;
const DIR_INS_BUF: u8 = 3;

#[derive(Clone, Debug)]
pub(super) enum ResolvedMatch {
    Exact(Range<usize>),
    Fuzzy {
        byte_range: Range<usize>,
        /// Aligned `(buffer_row, query_row)` pairs where trimmed lines matched.
        line_pairs: Vec<(u32, u32)>,
    },
}

/// Scans `snapshot` bytes across `Rope` chunks using Knuth-Morris-Pratt without allocating a
/// full-buffer `String`, stopping once `max_matches` matches are found.
pub fn find_exact_matches(
    snapshot: &BufferSnapshot,
    needle: &str,
    max_matches: usize,
) -> Vec<Range<usize>> {
    let pat = needle.as_bytes();
    if pat.is_empty() || max_matches == 0 || pat.len() > snapshot.len() {
        return Vec::new();
    }
    let lps = build_kmp_lps(pat);
    let mut matches = Vec::with_capacity(max_matches.min(4));
    let mut matched = 0usize;
    let mut global_idx = 0usize;

    'outer: for chunk in snapshot.bytes_in_range(0..snapshot.len()) {
        for &byte in chunk {
            while matched > 0 && byte != pat[matched] {
                matched = lps[matched - 1];
            }
            if byte == pat[matched] {
                matched += 1;
                if matched == pat.len() {
                    let end = global_idx + 1;
                    let start = end - pat.len();
                    matches.push(start..end);
                    if matches.len() >= max_matches {
                        break 'outer;
                    }
                    matched = lps[matched - 1];
                }
            }
            global_idx += 1;
        }
    }
    matches
}

fn build_kmp_lps(pat: &[u8]) -> Vec<usize> {
    let mut lps = vec![0usize; pat.len()];
    let mut len = 0usize;
    let mut i = 1usize;
    while i < pat.len() {
        if pat[i] == pat[len] {
            len += 1;
            lps[i] = len;
            i += 1;
        } else if len != 0 {
            len = lps[len - 1];
        } else {
            lps[i] = 0;
            i += 1;
        }
    }
    lps
}

pub(super) fn resolve_unique_match(
    snapshot: &BufferSnapshot,
    needle: &str,
    line_hint: Option<u32>,
) -> Result<ResolvedMatch, EditMatchError> {
    if needle.is_empty() {
        return Err(EditMatchError::EmptyTarget);
    }
    let exact_cap = if line_hint.is_some() {
        16
    } else {
        MAX_EXACT_MATCHES
    };
    let exact = find_exact_matches(snapshot, needle, exact_cap);
    match exact.as_slice() {
        [single] => return Ok(ResolvedMatch::Exact(single.clone())),
        many if many.len() >= 2 => {
            if let Some(hint_1based) = line_hint
                && let Some(chosen) = pick_by_line_hint(many, hint_1based, |r| {
                    snapshot.offset_to_point(r.start).row
                })
            {
                return Ok(ResolvedMatch::Exact(chosen.clone()));
            }
            return Err(EditMatchError::Ambiguous {
                match_count_at_least: many.len(),
            });
        }
        _ => {}
    }

    find_fuzzy_match(snapshot, needle, line_hint)
}

fn pick_by_line_hint<T>(items: &[T], hint_1based: u32, row_of: impl Fn(&T) -> u32) -> Option<&T> {
    let target_row = hint_1based.saturating_sub(1);
    let mut best_idx = None;
    let mut best_dist = u32::MAX;
    let mut tied = false;

    for (idx, item) in items.iter().enumerate() {
        let dist = row_of(item).abs_diff(target_row);
        if dist < best_dist {
            best_dist = dist;
            best_idx = Some(idx);
            tied = false;
        } else if dist == best_dist {
            tied = true;
        }
    }
    if !tied && best_dist <= LINE_HINT_TOLERANCE {
        best_idx.map(|i| &items[i])
    } else {
        None
    }
}

#[derive(Clone, Copy, Default)]
struct DpCell {
    cost: u32,
    matched_all: u32,
    matched_non_empty: u32,
    dir: u8,
}

#[derive(Clone, Debug)]
struct FuzzyCandidate {
    row_range: Range<u32>,
    cost: u32,
    line_pairs: Vec<(u32, u32)>,
}

fn find_fuzzy_match(
    snapshot: &BufferSnapshot,
    needle: &str,
    line_hint: Option<u32>,
) -> Result<ResolvedMatch, EditMatchError> {
    let trailing_nl = needle.ends_with('\n');
    let query_body = needle.strip_suffix('\n').unwrap_or(needle);
    let query_lines: Vec<&str> = query_body.split('\n').collect();
    let q_trim: Vec<&str> = query_lines.iter().map(|l| l.trim()).collect();
    let m = q_trim.len();
    let non_empty_q = q_trim.iter().filter(|l| !l.is_empty()).count();
    if m == 0 || non_empty_q == 0 || snapshot.is_empty() {
        return Err(EditMatchError::NotFound);
    }

    let full_text = snapshot.text();
    let buf_lines: Vec<&str> = full_text.split('\n').collect();
    let b_trim: Vec<&str> = buf_lines.iter().map(|l| l.trim()).collect();
    let n = b_trim.len();
    if n == 0 || (m + 1).saturating_mul(n + 1) > MAX_DP_CELLS {
        return Err(EditMatchError::NotFound);
    }

    let stride = n + 1;
    let mut dp = vec![DpCell::default(); (m + 1) * stride];
    for i in 1..=m {
        dp[i * stride] = DpCell {
            cost: (i as u32) * DELETION_COST,
            matched_all: 0,
            matched_non_empty: 0,
            dir: DIR_DEL_QUERY,
        };
    }

    for i in 1..=m {
        let q_line = q_trim[i - 1];
        let q_non_empty = u32::from(!q_line.is_empty());
        for j in 1..=n {
            let b_line = b_trim[j - 1];
            let prev_diag = dp[(i - 1) * stride + (j - 1)];
            let is_eq = q_line == b_line;
            let mut best = DpCell {
                cost: prev_diag.cost + if is_eq { 0 } else { REPLACEMENT_COST },
                matched_all: prev_diag.matched_all + u32::from(is_eq),
                matched_non_empty: prev_diag.matched_non_empty + if is_eq { q_non_empty } else { 0 },
                dir: DIR_DIAG,
            };

            let prev_del = dp[(i - 1) * stride + j];
            let del_cost = prev_del.cost + DELETION_COST;
            if del_cost < best.cost {
                best = DpCell {
                    cost: del_cost,
                    matched_all: prev_del.matched_all,
                    matched_non_empty: prev_del.matched_non_empty,
                    dir: DIR_DEL_QUERY,
                };
            }

            if i < m {
                let prev_ins = dp[i * stride + (j - 1)];
                let ins_cost = prev_ins.cost + INSERTION_COST;
                if ins_cost < best.cost {
                    best = DpCell {
                        cost: ins_cost,
                        matched_all: prev_ins.matched_all,
                        matched_non_empty: prev_ins.matched_non_empty,
                        dir: DIR_INS_BUF,
                    };
                }
            }
            dp[i * stride + j] = best;
        }
    }

    let mut raw_candidates: Vec<FuzzyCandidate> = Vec::new();
    for end_j in 1..=n {
        let cell = dp[m * stride + end_j];
        let all_ratio = cell.matched_all as f32 / m as f32;
        let ne_ratio = cell.matched_non_empty as f32 / non_empty_q as f32;
        if all_ratio < MIN_MATCHED_RATIO || ne_ratio < MIN_MATCHED_RATIO {
            continue;
        }
        let (start_j, pairs) = backtrack_fuzzy(&dp, stride, m, end_j, &q_trim, &b_trim);
        if start_j < end_j {
            raw_candidates.push(FuzzyCandidate {
                row_range: (start_j as u32)..(end_j as u32),
                cost: cell.cost,
                line_pairs: pairs,
            });
        }
    }

    if raw_candidates.is_empty() {
        return Err(EditMatchError::NotFound);
    }

    // Collapse overlapping candidates into the single lowest-cost span per region.
    let mut distinct: Vec<FuzzyCandidate> = Vec::new();
    for cand in raw_candidates {
        if let Some(prev) = distinct
            .last_mut()
            .filter(|p| cand.row_range.start < p.row_range.end)
        {
            let prev_len = prev.row_range.end - prev.row_range.start;
            let cand_len = cand.row_range.end - cand.row_range.start;
            if cand.cost < prev.cost || (cand.cost == prev.cost && cand_len < prev_len) {
                *prev = cand;
            }
        } else {
            distinct.push(cand);
        }
    }

    let min_cost = distinct.iter().map(|c| c.cost).min().unwrap_or(0);
    let best: Vec<FuzzyCandidate> = distinct
        .into_iter()
        .filter(|c| c.cost == min_cost)
        .collect();

    let winner = match best.as_slice() {
        [only] => only,
        many => {
            if let Some(hint) = line_hint
                && let Some(chosen) = pick_by_line_hint(many, hint, |c| c.row_range.start)
            {
                chosen
            } else {
                return Err(EditMatchError::Ambiguous {
                    match_count_at_least: many.len(),
                });
            }
        }
    };

    let start_offset = Point::new(winner.row_range.start, 0).to_offset(snapshot);
    let total_rows = snapshot.row_count();
    let end_offset = if trailing_nl && winner.row_range.end < total_rows {
        Point::new(winner.row_range.end, 0).to_offset(snapshot)
    } else if winner.row_range.end < total_rows {
        Point::new(winner.row_range.end, 0)
            .to_offset(snapshot)
            .saturating_sub(1)
    } else {
        snapshot.len()
    };

    Ok(ResolvedMatch::Fuzzy {
        byte_range: start_offset..end_offset,
        line_pairs: winner.line_pairs.clone(),
    })
}

fn backtrack_fuzzy(
    dp: &[DpCell],
    stride: usize,
    m: usize,
    end_j: usize,
    q_trim: &[&str],
    b_trim: &[&str],
) -> (usize, Vec<(u32, u32)>) {
    let mut i = m;
    let mut j = end_j;
    let mut pairs = Vec::with_capacity(m);
    while i > 0 && j > 0 {
        match dp[i * stride + j].dir {
            DIR_DIAG => {
                if q_trim[i - 1] == b_trim[j - 1] {
                    pairs.push(((j - 1) as u32, (i - 1) as u32));
                }
                i -= 1;
                j -= 1;
            }
            DIR_DEL_QUERY => i -= 1,
            DIR_INS_BUF => j -= 1,
            DIR_STOP | _ => break,
        }
    }
    pairs.reverse();
    (j, pairs)
}
