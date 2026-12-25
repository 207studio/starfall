use crate::driver::EngineRegistry;
use sf_protocol::{EngineStatus, EngineTransport, RoleBinding, RolePlan, RoleTier, StarfallRole};

pub struct RoleResolver;

impl RoleResolver {
    pub fn resolve(statuses: &[EngineStatus]) -> Option<RolePlan> {
        Self::resolve_with(statuses, &EngineRegistry::builtin())
    }

    pub fn resolve_with(statuses: &[EngineStatus], registry: &EngineRegistry) -> Option<RolePlan> {
        let mut ready = Self::ready_oauth(statuses);
        ready.sort_by_key(|status| std::cmp::Reverse(status.priority));
        let primary = ready.first()?.id.as_str();
        let single_oauth = ready.len() == 1;
        let executor = ready.get(1).map_or(primary, |status| status.id.as_str());
        let sees = |id: &str| registry.get(id).is_some_and(|m| m.supports_image);
        let pick = |accept: &dyn Fn(&str) -> bool| {
            ready
                .iter()
                .map(|status| status.id.as_str())
                .find(|id| accept(id))
        };
        let vision_parser = pick(&|id| id != primary && sees(id))
            .or_else(|| pick(&sees))
            .unwrap_or(executor);
        let assessor = pick(&|id| id != executor && id != primary)
            .or_else(|| pick(&|id| id != executor))
            .unwrap_or(primary);
        Some(RolePlan {
            single_oauth,
            ready_oauth_engines: ready.iter().map(|status| status.id.clone()).collect(),
            context_keeper: binding(StarfallRole::ContextKeeper, primary),
            executor: binding(StarfallRole::Executor, executor),
            vision_parser: binding(StarfallRole::VisionParser, vision_parser),
            assessor: binding(StarfallRole::Assessor, assessor),
        })
    }

    pub fn ready_oauth(statuses: &[EngineStatus]) -> Vec<&EngineStatus> {
        statuses
            .iter()
            .filter(|s| {
                s.installed
                    && s.auth_ready
                    && s.subscription_zero_token
                    && s.transport != EngineTransport::BuiltinDemo
            })
            .collect()
    }
}

fn binding(role: StarfallRole, engine_id: &str) -> RoleBinding {
    use RoleTier::{Balanced, Fast, Reasoning};
    use StarfallRole::{Assessor, ContextKeeper, Executor, VisionParser};
    let known = matches!(engine_id, "claude-code" | "codex" | "gemini" | "aether");
    let (effort_hint, tier) = match (known, role) {
        (false, _) => (None, Balanced),
        (true, ContextKeeper) => (Some("high"), Reasoning),
        (true, Executor) => (Some("medium"), Balanced),
        (true, VisionParser | Assessor) => (Some("low"), Fast),
    };
    let model_hint = match (engine_id, role) {
        ("claude-code", ContextKeeper) => Some("claude-opus-4-6"),
        ("claude-code", Executor) => Some("claude-sonnet-4-6"),
        ("claude-code", VisionParser | Assessor) => Some("claude-haiku-4-5"),
        ("codex", VisionParser | Assessor) => Some("gpt-5-mini"),
        ("gemini", ContextKeeper) => Some("gemini-2.5-pro"),
        ("gemini", _) => Some("gemini-2.5-flash"),
        _ => None,
    };
    RoleBinding {
        role,
        engine_id: engine_id.into(),
        model_hint: model_hint.map(Into::into),
        effort_hint: effort_hint.map(Into::into),
        tier,
        session_isolated: !known || matches!(role, VisionParser | Assessor),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::EngineProbe;

    const ROLES: [StarfallRole; 4] = [
        StarfallRole::ContextKeeper,
        StarfallRole::Executor,
        StarfallRole::VisionParser,
        StarfallRole::Assessor,
    ];

    fn status(id: &str, priority: u32, subscription: bool) -> EngineStatus {
        EngineStatus {
            id: id.into(),
            display_name: id.into(),
            binary: id.into(),
            transport: if id == "aether" {
                EngineTransport::AetherBridge
            } else {
                EngineTransport::StreamJson
            },
            installed: true,
            auth_ready: true,
            subscription_zero_token: subscription,
            resolved_path: None,
            priority,
        }
    }

    fn demo() -> EngineStatus {
        EngineStatus {
            transport: EngineTransport::BuiltinDemo,
            ..status("demo", 1, true)
        }
    }

    fn hints(plan: &RolePlan, role: StarfallRole) -> (Option<&str>, Option<&str>, RoleTier, bool) {
        let b = plan.for_role(role);
        (
            b.model_hint.as_deref(),
            b.effort_hint.as_deref(),
            b.tier,
            b.session_isolated,
        )
    }

    fn single(id: &str) -> RolePlan {
        let plan = RoleResolver::resolve(&[demo(), status(id, 90, true)]).unwrap();
        assert!(plan.single_oauth);
        assert_eq!(plan.ready_oauth_engines, [id]);
        for role in ROLES {
            let b = plan.for_role(role);
            assert_eq!(b.engine_id, id);
            assert_eq!(b.role, role);
        }
        assert!(plan.vision_parser.session_isolated && plan.assessor.session_isolated);
        plan
    }

    #[test]
    fn claude_code_only_binds_all_roles_within_subscription() {
        let plan = single("claude-code");
        assert_eq!(
            ROLES.map(|role| hints(&plan, role)),
            [
                (
                    Some("claude-opus-4-6"),
                    Some("high"),
                    RoleTier::Reasoning,
                    false
                ),
                (
                    Some("claude-sonnet-4-6"),
                    Some("medium"),
                    RoleTier::Balanced,
                    false
                ),
                (Some("claude-haiku-4-5"), Some("low"), RoleTier::Fast, true),
                (Some("claude-haiku-4-5"), Some("low"), RoleTier::Fast, true),
            ]
        );
    }

    #[test]
    fn codex_only_binds_all_roles_within_subscription() {
        let plan = single("codex");
        assert_eq!(
            ROLES.map(|role| hints(&plan, role)),
            [
                (None, Some("high"), RoleTier::Reasoning, false),
                (None, Some("medium"), RoleTier::Balanced, false),
                (Some("gpt-5-mini"), Some("low"), RoleTier::Fast, true),
                (Some("gpt-5-mini"), Some("low"), RoleTier::Fast, true),
            ]
        );
    }

    #[test]
    fn gemini_only_binds_all_roles_within_subscription() {
        let plan = single("gemini");
        assert_eq!(
            ROLES.map(|role| hints(&plan, role)),
            [
                (
                    Some("gemini-2.5-pro"),
                    Some("high"),
                    RoleTier::Reasoning,
                    false
                ),
                (
                    Some("gemini-2.5-flash"),
                    Some("medium"),
                    RoleTier::Balanced,
                    false
                ),
                (Some("gemini-2.5-flash"), Some("low"), RoleTier::Fast, true),
                (Some("gemini-2.5-flash"), Some("low"), RoleTier::Fast, true),
            ]
        );
    }

    #[test]
    fn oauth_aether_only_is_auto_selected_and_binds_all_roles() {
        let statuses = [demo(), status("aether", 85, true)];
        assert_eq!(EngineProbe::auto_select(&statuses).unwrap().id, "aether");
        let plan = single("aether");
        assert_eq!(
            ROLES.map(|role| hints(&plan, role)),
            [
                (None, Some("high"), RoleTier::Reasoning, false),
                (None, Some("medium"), RoleTier::Balanced, false),
                (None, Some("low"), RoleTier::Fast, true),
                (None, Some("low"), RoleTier::Fast, true),
            ]
        );
    }

    #[test]
    fn api_key_only_aether_never_qualifies_as_oauth_subscription() {
        let paid = status("aether", 85, false);
        assert!(RoleResolver::resolve(std::slice::from_ref(&paid)).is_none());
        assert!(RoleResolver::resolve(&[demo(), paid.clone()]).is_none());
        let plan = RoleResolver::resolve(&[paid, status("codex", 100, true)]).unwrap();
        assert!(plan.single_oauth);
        assert_eq!(plan.ready_oauth_engines, ["codex"]);
        assert!(
            ROLES
                .iter()
                .all(|role| plan.for_role(*role).engine_id == "codex")
        );
    }

    #[test]
    fn unready_and_demo_engines_are_ignored() {
        let mut missing = status("codex", 100, true);
        missing.installed = false;
        let mut signed_out = status("gemini", 85, true);
        signed_out.auth_ready = false;
        assert!(RoleResolver::resolve(&[]).is_none());
        assert!(RoleResolver::resolve(&[demo(), missing, signed_out]).is_none());
    }

    #[test]
    fn generic_single_oauth_engine_isolates_every_role() {
        let plan = single("opencode");
        assert_eq!(
            ROLES.map(|role| hints(&plan, role)),
            [(None, None, RoleTier::Balanced, true); 4]
        );
    }

    #[test]
    fn multi_oauth_cross_routes_between_ready_engines() {
        let plan = RoleResolver::resolve(&[
            demo(),
            status("claude-code", 90, true),
            status("codex", 100, true),
        ])
        .unwrap();
        assert!(!plan.single_oauth);
        assert_eq!(plan.ready_oauth_engines, ["codex", "claude-code"]);
        assert_eq!(plan.context_keeper.engine_id, "codex");
        assert_eq!(plan.executor.engine_id, "claude-code");
        assert_eq!(plan.vision_parser.engine_id, "claude-code");
        assert_eq!(plan.assessor.engine_id, "codex");
        assert_ne!(plan.assessor.engine_id, plan.executor.engine_id);
        assert_eq!(
            hints(&plan, StarfallRole::Executor),
            (
                Some("claude-sonnet-4-6"),
                Some("medium"),
                RoleTier::Balanced,
                false
            )
        );
        assert_eq!(
            hints(&plan, StarfallRole::Assessor),
            (Some("gpt-5-mini"), Some("low"), RoleTier::Fast, true)
        );
    }

    #[test]
    fn multi_oauth_prefers_image_capable_engine_for_vision() {
        let plan = RoleResolver::resolve(&[
            status("codex", 100, true),
            status("pi", 95, true),
            status("gemini", 85, true),
        ])
        .unwrap();
        assert!(!plan.single_oauth);
        assert_eq!(plan.context_keeper.engine_id, "codex");
        assert_eq!(plan.executor.engine_id, "pi");
        assert_eq!(plan.vision_parser.engine_id, "gemini");
        assert_eq!(plan.assessor.engine_id, "gemini");
        let blind =
            RoleResolver::resolve(&[status("codex", 100, true), status("pi", 95, true)]).unwrap();
        assert_eq!(blind.vision_parser.engine_id, "codex");
    }
}
