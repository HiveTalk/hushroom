use super::*;

#[test]
fn calculates_exact_usd_cost_and_cache_hit_rate() {
    let usage = TokenUsage {
        input_tokens: 4_000,
        cached_tokens: 46_000,
        reasoning_tokens: 2_000,
        output_tokens: 1_000,
        context_limit: 200_000,
        cost_per_m_input: 3.0,      // 4k * $3/M = $0.0120
        cost_per_m_cached: 0.30,    // 46k * $0.30/M = $0.0138
        cost_per_m_reasoning: 15.0, // 2k * $15/M = $0.0300
        cost_per_m_output: 15.0,    // 1k * $15/M = $0.0150
        ttft_ms: 310,
        tokens_per_sec: 92.5,
    };

    assert_eq!(usage.total_tokens(), 53_000);
    assert!((usage.context_utilization() - 0.265).abs() < 1e-6);
    assert!((usage.cache_hit_rate() - 0.92).abs() < 1e-6);
    assert!((usage.total_cost_usd() - 0.0708).abs() < 1e-9);
    assert_eq!(format_token_usd(0.0142), "$0.0142");
    assert_eq!(format_token_usd(0.0), "$0.00");
    assert_eq!(format_token_count(142_800), "142,800");
}

#[test]
fn handles_zero_token_and_zero_context_edge_cases_without_nan() {
    let zero = TokenUsage {
        context_limit: 0,
        ..TokenUsage::default()
    };

    assert_eq!(zero.total_tokens(), 0);
    assert_eq!(zero.context_utilization(), 0.0);
    assert_eq!(zero.cache_hit_rate(), 0.0);
    assert_eq!(zero.total_cost_usd(), 0.0);
    assert_eq!(zero.segment_ratios(), [0.0, 0.0, 0.0, 0.0]);
}

#[test]
fn segment_ratios_sum_to_one_across_uneven_distributions() {
    let cases = [
        TokenUsage::new(1, 1, 1, 0),
        TokenUsage::new(13_337, 91_204, 7_771, 2_919),
        TokenUsage::new(0, 0, 0, 42),
        TokenUsage::new(50_000, 0, 50_000, 0),
    ];

    for c in cases {
        let ratios = c.segment_ratios();
        let sum: f32 = ratios.iter().sum();
        assert!(
            (sum - 1.0).abs() <= 1e-6,
            "Expected segment_ratios {:?} to sum to 1.0, got {sum}",
            ratios
        );
        if c.input_tokens == 0 {
            assert_eq!(ratios[0], 0.0);
        }
        if c.cached_tokens == 0 {
            assert_eq!(ratios[1], 0.0);
        }
        if c.reasoning_tokens == 0 {
            assert_eq!(ratios[2], 0.0);
        }
        if c.output_tokens == 0 {
            assert_eq!(ratios[3], 0.0);
        }
    }
}
