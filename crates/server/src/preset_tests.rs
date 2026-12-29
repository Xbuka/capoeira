use super::{check_admission, profile_defaults};
use crate::batch_rt::{CapDecision, cap_decision};

fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |key| {
        vars.iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.to_string())
    }
}

#[test]
fn default_profile_changes_nothing() {
    for profile in [None, Some(""), Some("default")] {
        assert!(profile_defaults(profile, env(&[])).unwrap().is_empty());
    }
}

#[test]
fn agent_profile_fills_only_unset_variables() {
    let all = profile_defaults(Some("agent"), env(&[])).unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.contains(&("LLMH_MIN_GEN_TOKENS", "256")));

    let kept = profile_defaults(Some("agent"), env(&[("LLMH_BATCH_CAP", "32768")])).unwrap();
    assert_eq!(kept.len(), 3);
    assert!(kept.iter().all(|(k, _)| *k != "LLMH_BATCH_CAP"));
}

#[test]
fn unknown_profile_is_rejected() {
    let error = profile_defaults(Some("agnet"), env(&[])).unwrap_err();
    assert!(error.contains("`agent`"));
}

#[test]
fn prompt_budget_admission_default_versus_agent() {
    // The v0.3 dogfood prompt: 738 tokens of tool-calling context.
    assert_eq!(
        cap_decision(738, 2048, 2048, 2048),
        CapDecision::RejectedBudgetTooSmall {
            available: 1310,
            min_gen: 2048
        }
    );
    assert_eq!(cap_decision(738, 2048, 16384, 256), CapDecision::Ok);
    assert_eq!(
        cap_decision(16000, 2048, 16384, 256),
        CapDecision::Clamped { available: 384 }
    );
    assert_eq!(
        cap_decision(16384, 16, 16384, 256),
        CapDecision::RejectedPromptTooLarge
    );
}

#[test]
fn admission_check_warns_on_defaults_and_fails_on_explicit_misconfiguration() {
    let on = ("LLMH_BATCH_DECODE", "1");
    assert_eq!(check_admission(env(&[])).unwrap(), None);
    assert!(check_admission(env(&[on])).unwrap().is_some());

    let explicit = [on, ("LLMH_MIN_GEN_TOKENS", "4096")];
    assert!(check_admission(env(&explicit)).is_err());

    let junk = [on, ("LLMH_BATCH_CAP", "16k")];
    assert!(
        check_admission(env(&junk))
            .unwrap_err()
            .contains("LLMH_BATCH_CAP")
    );

    let agent = profile_defaults(Some("agent"), env(&[on])).unwrap();
    let mut vars = vec![on];
    vars.extend(agent);
    assert_eq!(check_admission(env(&vars)).unwrap(), None);
}
