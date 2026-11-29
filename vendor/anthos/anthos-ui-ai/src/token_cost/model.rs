/// Token counts, per-million USD pricing rates, context capacity, and latency telemetry
/// for an LLM inference turn or session.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub reasoning_tokens: u64,
    pub output_tokens: u64,
    pub context_limit: u64,
    pub cost_per_m_input: f64,
    pub cost_per_m_cached: f64,
    pub cost_per_m_reasoning: f64,
    pub cost_per_m_output: f64,
    pub ttft_ms: u32,
    pub tokens_per_sec: f32,
}

impl Default for TokenUsage {
    fn default() -> Self {
        Self {
            input_tokens: 0,
            cached_tokens: 0,
            reasoning_tokens: 0,
            output_tokens: 0,
            context_limit: 200_000,
            cost_per_m_input: 0.0,
            cost_per_m_cached: 0.0,
            cost_per_m_reasoning: 0.0,
            cost_per_m_output: 0.0,
            ttft_ms: 0,
            tokens_per_sec: 0.0,
        }
    }
}

impl TokenUsage {
    pub const fn new(
        input_tokens: u64,
        cached_tokens: u64,
        reasoning_tokens: u64,
        output_tokens: u64,
    ) -> Self {
        Self {
            input_tokens,
            cached_tokens,
            reasoning_tokens,
            output_tokens,
            context_limit: 200_000,
            cost_per_m_input: 0.0,
            cost_per_m_cached: 0.0,
            cost_per_m_reasoning: 0.0,
            cost_per_m_output: 0.0,
            ttft_ms: 0,
            tokens_per_sec: 0.0,
        }
    }

    pub const fn context_limit(mut self, limit: u64) -> Self {
        self.context_limit = limit;
        self
    }

    pub const fn rates(
        mut self,
        per_m_input: f64,
        per_m_cached: f64,
        per_m_reasoning: f64,
        per_m_output: f64,
    ) -> Self {
        self.cost_per_m_input = per_m_input;
        self.cost_per_m_cached = per_m_cached;
        self.cost_per_m_reasoning = per_m_reasoning;
        self.cost_per_m_output = per_m_output;
        self
    }

    pub const fn telemetry(mut self, ttft_ms: u32, tokens_per_sec: f32) -> Self {
        self.ttft_ms = ttft_ms;
        self.tokens_per_sec = tokens_per_sec;
        self
    }

    /// Total tokens across `[Input, Cache Read, Reasoning, Output]`.
    pub const fn total_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.cached_tokens)
            .saturating_add(self.reasoning_tokens)
            .saturating_add(self.output_tokens)
    }

    /// Context window utilization ratio clamped to `0.0..=1.0` (`0.0` when `context_limit == 0`).
    pub fn context_utilization(&self) -> f32 {
        if self.context_limit == 0 {
            return 0.0;
        }
        ((self.total_tokens() as f64) / (self.context_limit as f64)).clamp(0.0, 1.0) as f32
    }

    /// USD cost for uncached input tokens.
    pub fn input_cost_usd(&self) -> f64 {
        (self.input_tokens as f64 / 1_000_000.0) * self.cost_per_m_input.max(0.0)
    }

    /// USD cost for cached prompt read tokens.
    pub fn cached_cost_usd(&self) -> f64 {
        (self.cached_tokens as f64 / 1_000_000.0) * self.cost_per_m_cached.max(0.0)
    }

    /// USD cost for reasoning / thinking tokens.
    pub fn reasoning_cost_usd(&self) -> f64 {
        (self.reasoning_tokens as f64 / 1_000_000.0) * self.cost_per_m_reasoning.max(0.0)
    }

    /// USD cost for generated output tokens.
    pub fn output_cost_usd(&self) -> f64 {
        (self.output_tokens as f64 / 1_000_000.0) * self.cost_per_m_output.max(0.0)
    }

    /// Combined USD cost across all four token categories.
    pub fn total_cost_usd(&self) -> f64 {
        self.input_cost_usd()
            + self.cached_cost_usd()
            + self.reasoning_cost_usd()
            + self.output_cost_usd()
    }

    /// Prompt cache hit ratio `cached / (input + cached)` in `0.0..=1.0` (`0.0` when prompt is empty).
    pub fn cache_hit_rate(&self) -> f32 {
        let prompt_total = self.input_tokens.saturating_add(self.cached_tokens);
        if prompt_total == 0 {
            return 0.0;
        }
        ((self.cached_tokens as f64) / (prompt_total as f64)).clamp(0.0, 1.0) as f32
    }

    /// Normalized `[Input, Cache Read, Reasoning, Output]` shares summing cleanly to `1.0`
    /// whenever `total_tokens() > 0` (and `[0.0; 4]` when `total_tokens() == 0`).
    pub fn segment_ratios(&self) -> [f32; 4] {
        let total = self.total_tokens();
        if total == 0 {
            return [0.0; 4];
        }
        let counts = [
            self.input_tokens,
            self.cached_tokens,
            self.reasoning_tokens,
            self.output_tokens,
        ];
        let total_f = total as f64;
        let mut ratios = [0.0f32; 4];
        let mut last_nonzero = None;
        for (i, &c) in counts.iter().enumerate() {
            if c > 0 {
                ratios[i] = (c as f64 / total_f) as f32;
                last_nonzero = Some(i);
            }
        }
        if let Some(last) = last_nonzero {
            let prefix_sum: f32 = ratios
                .iter()
                .enumerate()
                .filter(|&(i, _)| i != last)
                .map(|(_, &r)| r)
                .sum();
            ratios[last] = (1.0 - prefix_sum).max(0.0);
        }
        ratios
    }
}

/// Formats an integer with comma thousands separators (`142800` -> `"142,800"`).
pub fn format_token_count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (digits.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Formats compact context window capacities (`200000` -> `"200k"`, `1048576` -> `"1.0M"`).
pub fn format_compact_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        if n % 1_000 == 0 {
            format!("{}k", n / 1_000)
        } else {
            format!("{:.1}k", n as f64 / 1_000.0)
        }
    } else {
        n.to_string()
    }
}

/// Formats USD telemetry totals (`0.0` -> `"$0.00"`, `0.0142` -> `"$0.0142"`, `2.45` -> `"$2.45"`).
pub fn format_token_usd(usd: f64) -> String {
    let clamped = usd.max(0.0);
    if clamped < 0.000_05 {
        "$0.00".to_string()
    } else if clamped < 1.0 {
        format!("${clamped:.4}")
    } else {
        format!("${clamped:.2}")
    }
}
