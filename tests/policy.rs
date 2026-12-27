use cedar_policy::{
    Authorizer, Context, Decision, Entities, Entity, EntityUid, PolicySet, Request,
};
use dekopon_provider_sdk::provider;
use dekopon_sentry_provider::Sentry;
use serde_json::json;

#[test]
fn readme_grants_only_the_two_reads_to_the_group_on_one_agent() {
    let source = include_str!("../README.md")
        .split_once("```cedar\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    let policies: PolicySet = source.parse().unwrap();
    let member: EntityUid = r#"Dekopon::Principal::"member""#.parse().unwrap();
    let outsider = r#"Dekopon::Principal::"outsider""#.parse().unwrap();
    let group = r#"Dekopon::Group::"triage""#.parse().unwrap();
    let entities =
        Entities::from_entities([Entity::new_no_attrs(member.clone(), [group].into())], None)
            .unwrap();
    let authorizer = Authorizer::new();
    let check = |principal: &EntityUid, action: &str, agent: &str, via: &str, provider: &str| {
        let request = Request::new(
            principal.clone(),
            format!(r#"Dekopon::Action::"{action}""#).parse().unwrap(),
            format!(r#"Dekopon::Provider::"{provider}""#)
                .parse()
                .unwrap(),
            Context::from_json_value(json!({"agent":agent,"via":via}), None).unwrap(),
            None,
        )
        .unwrap();
        authorizer
            .is_authorized(&request, &policies, &entities)
            .decision()
    };
    let gateway = "dekopon-gatewayd";
    for capability in provider::manifest::<Sentry>().unwrap().capabilities {
        let id = capability.id.to_string();
        assert_eq!(
            check(&member, &id, "assistant", gateway, "sentry"),
            Decision::Allow
        );
        assert_eq!(
            check(&outsider, &id, "assistant", gateway, "sentry"),
            Decision::Deny
        );
        assert_eq!(
            check(&member, &id, "other", gateway, "sentry"),
            Decision::Deny
        );
        assert_eq!(
            check(&member, &id, "assistant", "other", "sentry"),
            Decision::Deny
        );
        assert_eq!(
            check(&member, &id, "assistant", gateway, "other"),
            Decision::Deny
        );
    }
    assert_eq!(
        check(
            &member,
            "sentry.issue.write",
            "assistant",
            gateway,
            "sentry"
        ),
        Decision::Deny
    );
}
