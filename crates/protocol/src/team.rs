//! Settings for delegated work.

use std::num::NonZeroU8;

use serde::{Deserialize, Deserializer, de::Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
    Lookup,
    Mechanical,
    Implement,
    Hard,
    Review,
}

impl TaskKind {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "lookup" => Some(Self::Lookup),
            "mechanical" => Some(Self::Mechanical),
            "implement" => Some(Self::Implement),
            "hard" => Some(Self::Hard),
            "review" => Some(Self::Review),
            _ => None,
        }
    }

    pub fn can_write(self) -> bool {
        matches!(self, Self::Mechanical | Self::Implement)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelChoice {
    pub provider: String,
    pub model: String,
    /// Resolve a model family from the catalog if the exact identifier is absent.
    pub model_prefix: Option<String>,
}

/// Each inner list contains alternatives at the same step of the ladder.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct TeamPolicy {
    pub lookup: Vec<Vec<ModelChoice>>,
    pub mechanical: Vec<Vec<ModelChoice>>,
    pub implement: Vec<Vec<ModelChoice>>,
    pub hard: Vec<Vec<ModelChoice>>,
    pub review: Vec<Vec<ModelChoice>>,
    pub cross_review: bool,
    pub escalate: bool,
    #[serde(deserialize_with = "review_rejections")]
    pub review_rejections: NonZeroU8,
}

impl TeamPolicy {
    pub fn ladder(&self, kind: TaskKind) -> &[Vec<ModelChoice>] {
        match kind {
            TaskKind::Lookup => &self.lookup,
            TaskKind::Mechanical => &self.mechanical,
            TaskKind::Implement => &self.implement,
            TaskKind::Hard => &self.hard,
            TaskKind::Review => &self.review,
        }
    }
}

impl Default for TeamPolicy {
    fn default() -> Self {
        let claude = |family: &str| {
            vec![ModelChoice {
                provider: "claude".into(),
                model: family.into(),
                model_prefix: Some(format!("claude-{family}-")),
            }]
        };
        Self {
            lookup: vec![claude("haiku")],
            mechanical: vec![claude("haiku"), claude("sonnet")],
            implement: vec![claude("sonnet"), claude("opus")],
            hard: vec![claude("opus")],
            review: vec![claude("sonnet"), claude("opus")],
            cross_review: true,
            escalate: true,
            review_rejections: NonZeroU8::new(2).unwrap(),
        }
    }
}

fn review_rejections<'de, D: Deserializer<'de>>(deserializer: D) -> Result<NonZeroU8, D::Error> {
    NonZeroU8::deserialize(deserializer)
        .map_err(|_| D::Error::custom("set review_rejections to an integer from 1 to 255"))
}
