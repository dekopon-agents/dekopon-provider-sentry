@id("sentry-triage")
permit(principal in Dekopon::Group::"triage",
       action in [Dekopon::Action::"sentry.issues.list",
                  Dekopon::Action::"sentry.issue.read"],
       resource == Dekopon::Provider::"sentry")
when { context has agent && context.agent == "assistant"
    && context has via && context.via == "dekopon-gatewayd" };

// The broker lets any agent use its default login. This keeps the login to these people, this agent and
// these two reads, whatever else is permitted.
@id("sentry-login")
forbid(principal, action == Dekopon::Action::"secret.use",
       resource == Dekopon::Secret::"drn:secret:sentry/app")
unless { principal in Dekopon::Group::"triage"
      && context has agent && context.agent == "assistant"
      && context has via && context.via == "dekopon-gatewayd"
      && context.provider == "sentry" && context.sink == "httpBearer"
      && context.selection == "default"
      && ["sentry.issues.list", "sentry.issue.read"].contains(context.capability) };
