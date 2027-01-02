//! Declarative ordered output pipeline (#359). The default sequence matches
//! the historical fixed order; users may disable or reorder deterministic
//! steps globally or per app profile. AI polish/translation stay outside this
//! deterministic layer (as before).

use serde::{Deserialize, Serialize};

pub const STEP_IDS: &[&str] = &[
    "snippets",
    "voice_commands",
    "punctuation",
    "cleanup",
    "dictionary",
    "trailing_space",
];

fn default_enabled() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PipelineStep {
    pub id: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

pub fn default_steps() -> Vec<PipelineStep> {
    STEP_IDS
        .iter()
        .map(|id| PipelineStep {
            id: (*id).to_string(),
            enabled: true,
        })
        .collect()
}

/// Normalize a step list: known ids only, no duplicates, missing known steps
/// appended disabled so a saved order always renders all controls.
pub fn normalize_steps(input: &[PipelineStep]) -> Vec<PipelineStep> {
    let mut out: Vec<PipelineStep> = Vec::new();
    for step in input {
        let id = step.id.trim();
        if !STEP_IDS.contains(&id) || out.iter().any(|existing| existing.id == id) {
            continue;
        }
        out.push(PipelineStep {
            id: id.to_string(),
            enabled: step.enabled,
        });
    }
    if out.is_empty() {
        return default_steps();
    }
    for id in STEP_IDS {
        if !out.iter().any(|step| step.id == *id) {
            out.push(PipelineStep {
                id: (*id).to_string(),
                enabled: false,
            });
        }
    }
    out
}

pub fn resolved_steps(input: Option<&[PipelineStep]>) -> Vec<PipelineStep> {
    match input {
        Some(steps) if !steps.is_empty() => normalize_steps(steps),
        _ => default_steps(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_order_matches_legacy_pipeline() {
        let steps = default_steps();
        let ids: Vec<&str> = steps.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "snippets",
                "voice_commands",
                "punctuation",
                "cleanup",
                "dictionary",
                "trailing_space"
            ]
        );
        assert!(steps.iter().all(|s| s.enabled));
    }

    #[test]
    fn normalization_drops_unknown_dupes_and_appends_missing() {
        let input = vec![
            PipelineStep {
                id: "dictionary".into(),
                enabled: true,
            },
            PipelineStep {
                id: "bogus".into(),
                enabled: true,
            },
            PipelineStep {
                id: "dictionary".into(),
                enabled: false,
            },
            PipelineStep {
                id: "snippets".into(),
                enabled: false,
            },
        ];
        let out = normalize_steps(&input);
        assert_eq!(out[0].id, "dictionary");
        assert!(out[0].enabled);
        assert_eq!(out[1].id, "snippets");
        assert!(!out[1].enabled);
        assert_eq!(out.len(), STEP_IDS.len());
        assert!(out.iter().any(|s| s.id == "cleanup" && !s.enabled));
    }

    #[test]
    fn empty_input_falls_back_to_defaults() {
        assert_eq!(resolved_steps(None), default_steps());
        assert_eq!(resolved_steps(Some(&[])), default_steps());
    }
}
