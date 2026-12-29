//! Serve profiles (`CAPOEIRA_PROFILE`) and boot-time validation of the
//! prompt-budget admission settings.

use crate::batch_rt::{DEFAULT_MIN_GEN_TOKENS, resolve_batch_cap_from};

/// 16K context, one slot and a small generation floor, for tool-calling agents.
const AGENT_PRESET: [(&str, &str); 4] = [
    ("LLMH_KV_CAP", "16384"),
    ("LLMH_BATCH_CAP", "16384"),
    ("LLMH_MAX_BATCH_SLOTS", "1"),
    ("LLMH_MIN_GEN_TOKENS", "256"),
];

/// Variables the profile adds. Anything already set by the operator is kept.
pub fn profile_defaults(
    profile: Option<&str>,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Vec<(&'static str, &'static str)>, String> {
    match profile.map(str::trim) {
        None | Some("") | Some("default") => Ok(Vec::new()),
        Some("agent") => Ok(AGENT_PRESET
            .into_iter()
            .filter(|(key, _)| env(key).is_none_or(|v| v.trim().is_empty()))
            .collect()),
        Some(other) => Err(format!(
            "unsupported CAPOEIRA_PROFILE={other:?}; expected `agent` or `default`"
        )),
    }
}

fn parse_tokens(key: &str, raw: Option<String>) -> Result<Option<usize>, String> {
    match raw.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(value) => match value.parse::<usize>() {
            Ok(n) if n > 0 => Ok(Some(n)),
            _ => Err(format!(
                "{key}={value:?} is not a positive integer; unset it or pass a token count"
            )),
        },
    }
}

/// Check the batch cap against the generation floor. Returns a warning when the
/// built-in defaults would reject tool-calling prompts, and an error when the
/// operator asked for a combination that cannot admit them.
pub fn check_admission(env: impl Fn(&str) -> Option<String>) -> Result<Option<String>, String> {
    let batch_decode = matches!(
        env("LLMH_BATCH_DECODE").as_deref().map(str::trim),
        Some("1" | "true" | "on")
    );
    if !batch_decode {
        return Ok(None);
    }
    let cap = parse_tokens("LLMH_BATCH_CAP", env("LLMH_BATCH_CAP"))?;
    let cap = resolve_batch_cap_from(cap).effective;
    let explicit = parse_tokens("LLMH_MIN_GEN_TOKENS", env("LLMH_MIN_GEN_TOKENS"))?;
    let min_gen = explicit.unwrap_or(DEFAULT_MIN_GEN_TOKENS);
    if min_gen < cap {
        return Ok(None);
    }
    let detail = format!(
        "LLMH_MIN_GEN_TOKENS={min_gen} leaves no prompt room under an effective batch cap of {cap}"
    );
    let fix = "raise LLMH_BATCH_CAP, lower LLMH_MIN_GEN_TOKENS, or set CAPOEIRA_PROFILE=agent";
    if explicit.is_some() {
        Err(format!("{detail}; {fix}"))
    } else {
        Ok(Some(format!("{detail} for long requests; {fix}")))
    }
}

#[cfg(test)]
#[path = "preset_tests.rs"]
mod preset_tests;
