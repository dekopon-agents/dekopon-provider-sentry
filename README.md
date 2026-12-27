# Sentry for Dekopon

Run `sentry issues --since 24h` to rank unresolved errors by people affected.
Open a result with `sentry issue APP-42`, its number or a quoted Sentry link.
The [embedded skill](skills/sentry/SKILL.md) helps an agent follow the frames
back to source. Only Sentry shows the private message.

## Set up one project

Install the released `sentry-provider.wasm` in the broker and mount its skill.
Set the API hostname without a scheme, the organization slug, the numeric
project ID and the exact environment name. For hosted Sentry, use the
organization's own hostname (such as `sample.sentry.io`) so pasted issue
links match the configured host.

```yaml
providerSettings:
  sentry:
    apiHost: sample.example.invalid
    organization: sample
    projectId: 7
    environment: production
```

Limit the service account to that project and start with `event:read`.
Keep the bearer credential in the broker's secret store. Bind it to these
two capabilities, HTTPS GET on the configured host and the path prefix
`/api/0/organizations/sample/issues/`. Allow one request for the list and
two for a detail. Use the broker's default 4 MiB response limit. The
component accepts bodies up to 4,032 KiB, leaving 64 KiB for headers.
If the broker limit is exceeded first, the broker rejects the call.

Add this Cedar grant for the triage group on an agent its members can already
use. Replace the group and agent names to match the deployment.

```cedar
@id("sentry-triage")
permit(principal in Dekopon::Group::"triage",
       action in [Dekopon::Action::"sentry.issues.list",
                  Dekopon::Action::"sentry.issue.read"],
       resource == Dekopon::Provider::"sentry")
when { context has agent && context.agent == "assistant"
    && context has via && context.via == "dekopon-gatewayd" };
```

Check the configuration with `dekopon-brokerd check`. Compare counts with
the Sentry page before granting wider access. Code identifiers, relative
Ruby and Python paths and release identifiers can themselves contain names.
The provider shows hexadecimal commits and three-part versions, optionally
prefixed with `package@`. Other release labels may be hidden.
Use the link or issue number if a short ID fails to resolve.

## Local validation

With [provider-workflows](https://github.com/dekopon-agents/provider-workflows)
checked out alongside this repository, run the component tests against
synthetic responses.

```sh
../provider-workflows/build.sh
DEKOPON_PROVIDER_COMPONENT="$PWD/sentry-provider.wasm" cargo test --locked
```

Licensed under Apache-2.0 or MIT, at your option.
