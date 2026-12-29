use cedar_policy::{
    Authorizer, Context, Decision, Entities, Entity, EntityUid, PolicySet, Request,
};
use dekopon_provider_sdk::provider;
use dekopon_sentry_provider::Sentry;
use serde_json::{Value, json};

#[test]
fn readme_grants_only_the_two_reads_to_the_group_on_one_agent() {
    let source = include_str!("../README.md")
        .split_once("```cedar\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    // Plain Cedar lacks the broker's built-in permit for default credentials.
    let policies: PolicySet = format!(
        r#"{source}
        permit(principal, action == Dekopon::Action::"secret.use", resource)
        when {{ context.selection == "default" }};"#
    )
    .parse()
    .unwrap();
    let member: EntityUid = r#"Dekopon::Principal::"member""#.parse().unwrap();
    let outsider = r#"Dekopon::Principal::"outsider""#.parse().unwrap();
    let group = r#"Dekopon::Group::"triage""#.parse().unwrap();
    let entities =
        Entities::from_entities([Entity::new_no_attrs(member.clone(), [group].into())], None)
            .unwrap();
    let authorizer = Authorizer::new();
    let check = |principal: &EntityUid, action: &str, resource: &str, context: Value| {
        let request = Request::new(
            principal.clone(),
            format!(r#"Dekopon::Action::"{action}""#).parse().unwrap(),
            resource.parse().unwrap(),
            Context::from_json_value(context, None).unwrap(),
            None,
        )
        .unwrap();
        let response = authorizer.is_authorized(&request, &policies, &entities);
        assert_eq!(response.diagnostics().errors().count(), 0);
        response.decision()
    };
    let gateway = "dekopon-gatewayd";
    for capability in provider::manifest::<Sentry>().unwrap().capabilities {
        let id = capability.id.to_string();
        for (principal, agent, via, provider, expected) in [
            (&member, "assistant", gateway, "sentry", Decision::Allow),
            (&outsider, "assistant", gateway, "sentry", Decision::Deny),
            (&member, "other", gateway, "sentry", Decision::Deny),
            (&member, "assistant", "other", "sentry", Decision::Deny),
            (&member, "assistant", gateway, "other", Decision::Deny),
        ] {
            let resource = format!(r#"Dekopon::Provider::"{provider}""#);
            let mut context = json!({"agent":agent, "via":via});
            assert_eq!(check(principal, &id, &resource, context.clone()), expected);
            context["capability"] = json!(id);
            context["provider"] = json!(provider);
            context["sink"] = json!("httpBearer");
            context["selection"] = json!("default");
            assert_eq!(
                check(
                    principal,
                    "secret.use",
                    r#"Dekopon::Secret::"drn:secret:sentry/app""#,
                    context
                ),
                expected
            );
        }
    }
    assert_eq!(
        check(
            &member,
            "sentry.issue.write",
            r#"Dekopon::Provider::"sentry""#,
            json!({"agent":"assistant", "via":gateway}),
        ),
        Decision::Deny
    );
}
