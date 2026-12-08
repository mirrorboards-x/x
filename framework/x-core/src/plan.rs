//! The plan a command signs is the plan the person saw (x-spec, "Plan i zgoda"). A command
//! computes its plan with the function of its plan query and signs what that plan shows; when
//! its request carries the digest of the plan the person saw, the two digests must be equal.

use serde::Serialize;

use crate::{Failure, PlanDigest};
use korea_core::neutral::PLAN_CHANGED;

/// Refuses with Korea's `plan_changed` when `seen`, the digest of the plan the person saw, is
/// not the digest of `plan`, the plan's response the command computed now and acts on. Without
/// a digest, consent was given in advance and the command acts on its own plan.
pub fn refuse_a_changed_plan<Plan: Serialize>(
    plan: &Plan,
    seen: Option<&PlanDigest>,
) -> Result<(), Failure> {
    let Some(seen) = seen else {
        return Ok(());
    };

    let changed = |problem: String| {
        PLAN_CHANGED.failure(format!(
            "{problem}; nothing was signed, show the plan again"
        ))
    };
    let plan = serde_json::to_value(plan)
        .map_err(|error| changed(format!("the plan has no digest: {error}")))?;
    if PlanDigest::of_plan(&plan) != *seen {
        return Err(changed(
            "the plan changed after the person saw it, e.g. its fee".to_owned(),
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_plan_is_the_seen_one_only_by_its_digest() {
        let plan =
            json!({"plan": {"steps": ["pay 3750 uakt"], "consent": "required"}, "fee": "3750"});
        let seen = PlanDigest::of_plan(&plan);
        let other =
            json!({"plan": {"steps": ["pay 375000 uakt"], "consent": "required"}, "fee": "375000"});

        assert_eq!(refuse_a_changed_plan(&plan, Some(&seen)), Ok(()));
        assert_eq!(refuse_a_changed_plan(&other, None), Ok(()));
        let refused = refuse_a_changed_plan(&other, Some(&seen)).unwrap_err();
        assert_eq!(refused.code, "plan_changed");
    }
}
