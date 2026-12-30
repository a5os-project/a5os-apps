//! A plan is an ordered list of exact actions that the person approved once.
use crate::{Action, ActionId, Caller, Error, MAX_ARGUMENTS, Result, Tier};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

pub const MAX_STEPS: usize = 4;

/// Start sends `[Step]` as JSON to `Describe`. A model proposes the same type,
/// so it has no place for `file`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub action: String,
    pub arguments: Value,
}

/// `Describe` returns one per step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepDescription {
    pub title: String,
    pub detail: String,
    pub tier: Tier,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Stands for the exact file that this describes. Only the broker reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

/// Start sends `[ReviewedStep]` as JSON to `RunReviewed`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedStep {
    pub action: String,
    pub arguments: Value,
    /// From the description that the person saw. A step with a file does not
    /// run without it, or once the file is another one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

impl ReviewedStep {
    pub fn new(step: Step, shown: &StepDescription) -> Self {
        Self {
            action: step.action,
            arguments: step.arguments,
            file: shown.file.clone(),
        }
    }
}

/// `RunReviewed` returns one per step. Finished steps are never rolled back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum StepResult {
    Done { result: Value },
    Failed { error: String, message: String },
    Skipped,
}

/// Reject the whole plan for one bad step. Dropping it could change what the
/// rest means.
fn parse<T: DeserializeOwned, R>(plan: &str, check: impl Fn(T) -> Result<R>) -> Result<Vec<R>> {
    if plan.len() > MAX_STEPS * MAX_ARGUMENTS {
        return Err(Error::invalid("The plan is too long."));
    }
    let steps: Vec<T> = serde_json::from_str(plan)
        .map_err(|_| Error::invalid("The plan is not a list of actions with arguments."))?;
    if !(1..=MAX_STEPS).contains(&steps.len()) {
        return Err(Error::invalid(format!(
            "A plan has 1 to {MAX_STEPS} steps."
        )));
    }
    steps.into_iter().map(check).collect()
}

fn action(name: &str, arguments: Value) -> Result<Action> {
    Action::build(
        Caller::Person,
        ActionId::for_caller(Caller::Person, name)?,
        arguments,
    )
}

/// A plan before its review.
pub fn parse_plan(plan: &str) -> Result<Vec<Action>> {
    parse(plan, |step: Step| action(&step.action, step.arguments))
}

/// A plan after its review, with what the person saw of each file.
pub fn parse_reviewed(plan: &str) -> Result<Vec<(Action, Option<String>)>> {
    parse(plan, |step: ReviewedStep| {
        let action = action(&step.action, step.arguments)?;
        if step.file.is_some() && action.path().is_none() {
            return Err(Error::invalid("This step has no file."));
        }
        Ok((action, step.file))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Code;
    use serde_json::json;

    fn code(plan: Value) -> Code {
        parse_plan(&plan.to_string()).unwrap_err().code
    }

    #[test]
    fn plans_are_checked_as_a_whole() {
        let bluetooth = json!({"action": "settings.set",
            "arguments": {"key": "bluetooth.enabled", "value": false}});
        let open = json!({"action": "files.open", "arguments": {"uri": "file:///home/a/b.pdf"}});
        let plan = parse_plan(&json!([bluetooth, open]).to_string()).unwrap();
        assert_eq!(plan[0].title(), "Turn off Bluetooth");
        assert_eq!(plan[1].title(), "Open b.pdf");

        assert_eq!(code(json!([])), Code::InvalidArguments);
        assert_eq!(code(json!(vec![&bluetooth; 5])), Code::InvalidArguments);
        assert_eq!(code(json!(bluetooth)), Code::InvalidArguments);
        assert_eq!(
            code(json!([bluetooth, {"action": "power.off", "arguments": {}}])),
            Code::UnknownAction
        );
        assert_eq!(
            code(json!([{"action": "windows.list", "arguments": {}}])),
            Code::Denied
        );
        assert_eq!(
            code(json!([{"action": "settings.open", "arguments": {"panel": "dock"}, "note": 1}])),
            Code::InvalidArguments
        );
        let long = "x".repeat(MAX_STEPS * MAX_ARGUMENTS);
        assert_eq!(
            code(json!([{"action": "files.search", "arguments": {"query": long}}])),
            Code::InvalidArguments
        );
    }

    #[test]
    fn a_reviewed_step_carries_the_file_that_was_shown() {
        let step = Step {
            action: "files.open".into(),
            arguments: json!({"uri": "file:///home/a/b.pdf"}),
        };
        let mut shown = StepDescription {
            title: "Open b.pdf".into(),
            detail: "~".into(),
            tier: Tier::Change,
            warning: None,
            file: None,
        };
        let run = |shown: &StepDescription| {
            let step = ReviewedStep::new(step.clone(), shown);
            parse_reviewed(&json!([step]).to_string()).unwrap()[0]
                .1
                .clone()
        };
        assert_eq!(run(&shown), None);
        shown.file = Some("7:42".into());
        assert_eq!(run(&shown).as_deref(), Some("7:42"));
        // A model writes a `Step`, which cannot carry one.
        let forged = json!([ReviewedStep::new(step.clone(), &shown)]);
        assert!(serde_json::from_value::<Vec<Step>>(forged.clone()).is_err());
        assert_eq!(code(forged), Code::InvalidArguments);
        // An older description has no such field.
        let old = r#"{"title": "t", "detail": "", "tier": "change"}"#;
        assert_eq!(
            serde_json::from_str::<StepDescription>(old).unwrap().file,
            None
        );
        let stray =
            json!([{"action": "settings.open", "arguments": {"panel": "dock"}, "file": "7:42"}]);
        assert!(parse_reviewed(&stray.to_string()).is_err());
    }

    #[test]
    fn results_keep_their_wire_format() {
        let results = [
            StepResult::Done {
                result: json!({"changed": true}),
            },
            StepResult::Failed {
                error: "not-found".into(),
                message: "Gone".into(),
            },
            StepResult::Skipped,
        ];
        let text = serde_json::to_string(&results).unwrap();
        assert_eq!(
            text,
            r#"[{"state":"done","result":{"changed":true}},{"state":"failed","error":"not-found","message":"Gone"},{"state":"skipped"}]"#
        );
        assert_eq!(
            serde_json::from_str::<Vec<StepResult>>(&text).unwrap(),
            results
        );
    }
}
