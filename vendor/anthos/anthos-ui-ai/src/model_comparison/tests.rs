use super::*;

#[test]
fn compares_ttft_throughput_and_cost_winners_accurately() {
    let a = ModelCandidate::new("claude-sonnet-4.6", "Anthropic", "resp A")
        .ttft_ms(165)
        .tokens_per_sec(94.2)
        .total_tokens(380)
        .cost_usd(0.0054);
    let b = ModelCandidate::new("gpt-5.4-mini", "OpenAI", "resp B")
        .ttft_ms(210)
        .tokens_per_sec(148.6)
        .total_tokens(410)
        .cost_usd(0.0019);

    let cmp = compare_arena_metrics(&a, &b);
    assert_eq!(cmp.faster_ttft, ArenaSideWinner::Left);
    assert_eq!(cmp.higher_throughput, ArenaSideWinner::Right);
    assert_eq!(cmp.lower_cost, ArenaSideWinner::Right);

    let tie_cmp = compare_arena_metrics(&a, &a);
    assert_eq!(tie_cmp.faster_ttft, ArenaSideWinner::Tie);
    assert_eq!(tie_cmp.higher_throughput, ArenaSideWinner::Tie);
    assert_eq!(tie_cmp.lower_cost, ArenaSideWinner::Tie);
}

#[test]
fn blind_mode_masks_identities_until_vote_is_cast() {
    let a = ModelCandidate::new("claude-sonnet-4.6", "Anthropic", "A");
    let b = ModelCandidate::new("gemini-3.1-pro", "Google", "B");

    assert!(!is_arena_identity_revealed(true, None));
    assert_eq!(
        resolve_arena_candidate_label(&a, true, true, None),
        ("Model A".to_string(), "Blind Arena".to_string())
    );
    assert_eq!(
        resolve_arena_candidate_label(&b, false, true, None),
        ("Model B".to_string(), "Blind Arena".to_string())
    );

    // Casting any vote unlocks true model names & providers
    for vote in ArenaVote::ALL {
        assert!(is_arena_identity_revealed(true, Some(vote)));
        assert_eq!(
            resolve_arena_candidate_label(&a, true, true, Some(vote)),
            ("claude-sonnet-4.6".to_string(), "Anthropic".to_string())
        );
        assert_eq!(
            resolve_arena_candidate_label(&b, false, true, Some(vote)),
            ("gemini-3.1-pro".to_string(), "Google".to_string())
        );
    }

    // Named mode (`blind_mode == false`) always reveals identities even before voting
    assert!(is_arena_identity_revealed(false, None));
    assert_eq!(
        resolve_arena_candidate_label(&a, true, false, None),
        ("claude-sonnet-4.6".to_string(), "Anthropic".to_string())
    );
}
