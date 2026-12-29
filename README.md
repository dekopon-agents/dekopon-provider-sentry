# Sentry for Dekopon

Run `sentry issues --since 24h` on the agent to see unresolved errors for
one project and environment, ranked by people affected. Open a result with
`sentry issue APP-1A`, its number or a quoted Sentry link. Expect an issue
summary and the newest project frames when available. Only Sentry shows
the private message. The [embedded skill](skills/sentry/SKILL.md) helps
trace the frames back to source.

## Try it offline

Check out [provider-workflows](https://github.com/dekopon-agents/provider-workflows)
alongside this repository. With rustup, jq and the version of wasm-tools
its CI pins, build the component and run the tests here. They use synthetic
responses and need no Sentry account or running gateway.

```sh
../provider-workflows/build.sh
DEKOPON_PROVIDER_COMPONENT="$PWD/sentry-provider.wasm" cargo test --locked
```

With [dekopon-brokerd](https://github.com/dekopon-agents/dekopon/releases)
on PATH, check the three files below in a private directory. This uses
a disposable stand-in for the token and makes no Sentry requests.

```sh
(
  set -eu
  umask 077
  dir=$(mktemp -d /tmp/sentry.XXXXXXXX)
  trap 'rm -rf "$dir"' EXIT
  dir=$(cd "$dir" && pwd -P)
  install -m 600 sentry-provider.wasm "$dir/"
  for file in broker.yaml secret-map.yaml policies.cedar; do
    awk -v file="$file" '
      $0 == "# " file || $0 == "// " file {copy=1; next}
      copy && /^`/ {exit}
      copy
    ' README.md |
      sed "s|/run/dekopon|$dir|g" > "$dir/$file"
  done
  mkdir "$dir/credentials"
  openssl rand -hex 32 > "$dir/credentials/sentry-token"
  dekopon-brokerd check --materialized "$dir/broker.yaml"
)
```

Expect both GET capabilities, `assistant` with the default Sentry login,
the `sentry-login` restriction and a final `ok`. This checks local files
and grants. The tests exercise the commands, Cedar decisions and HTTP
scope with synthetic inputs.

## Set up one project

In [Organization Settings → Service Accounts](https://docs.sentry.io/organization/service-accounts/),
choose **New Service Account** and **Specific projects**. Select just
the target project. Set **Issue & Event** to **Read** (`event:read`) and
everything else to **No Access**. Save and choose **Create Token**.

Have the operator mount the raw token without a `Bearer` prefix at the
`secureFile` path below, read-only in the broker. Use a broker-owned
regular file (0600) in a private directory (0700). Keep it out of the
gateway, agent workspace, provider settings and logs.

Place `sentry-provider.wasm` beside the broker configuration and mount its
embedded skill for the agent. Merge the example into the existing setup
for an agent the group can already use. Keep the deployment's socket,
gateway UID, attestor namespaces and subject mappings. The identities
below are synthetic.

Use the API hostname without a scheme, the organization slug, numeric
project ID and exact environment name. For hosted Sentry use the
organization's own hostname so pasted links match. Replace the host
throughout both YAML files and the slug in both issue paths.

```yaml
# broker.yaml
apiVersion: dekopon.dev/brokerd/v1alpha1
socketPath: /run/dekopon/broker.sock
secretMapPath: secret-map.yaml
policiesPath: policies.cedar
strict: true
providers: [sentry-provider.wasm]
identities:
  - uid: 501
    principal: dekopon-gatewayd
    attestor:
      namespaces: ["drn:slack:user:t0123abcd:*"]
principals:
  member:
    subjects: [drn:slack:user:t0123abcd:u0123abcd]
    groups: [triage]
  outsider:
    subjects: [drn:slack:user:t0123abcd:u0456abcd]
agents:
  assistant:
    credentials:
      sentry: { default: [drn:secret:sentry/app] }
providerSettings:
  sentry:
    apiHost: sample.example.invalid
    organization: sample
    projectId: 7
    environment: production
capabilities:
  sentry:
    constraints:
      timeoutMs: 10000
      http:
        allowedHosts: [sample.example.invalid]
        allowedMethods: [GET]
        maxRequestBytes: 16384
        maxResponseBytes: 4194304
    capabilities:
      sentry.issues.list:
        constraints: { http: { maxRequests: 1 } }
      sentry.issue.read:
        constraints: { http: { maxRequests: 2 } }
```

The provider proposes no login. The broker selects the agent's default
and adds the bearer only to matching HTTPS GETs. Pair each request budget
with the same number of injections. A list uses one GET. A detail uses
one for the issue and one for the latest or named event. The list sends
project and environment queries. The issue and latest event also need
the environment query.

```yaml
# secret-map.yaml
apiVersion: dekopon.dev/secret-map/v1alpha1
mapRevision: sentry-example
secrets:
  - drn: drn:secret:sentry/app
    source: { kind: secureFile, path: /run/dekopon/credentials/sentry-token }
    destinations: [sample.example.invalid]
    bindings:
      - id: sentry-list
        capabilities: [sentry.issues.list]
        sink: httpBearer
        allowedHosts: [sample.example.invalid]
        allowedMethods: [GET]
        allowedPaths: [{ match: exact, path: /api/0/organizations/sample/issues/ }]
        allowQuery: true
        maxInjections: 1
      - id: sentry-detail
        capabilities: [sentry.issue.read]
        sink: httpBearer
        allowedHosts: [sample.example.invalid]
        allowedMethods: [GET]
        allowedPaths: [{ match: segmentPrefix, path: /api/0/organizations/sample/issues }]
        allowQuery: true
        maxInjections: 2
```

The broker permits `secret.use` for default credentials. The `forbid`
limits this login to the same triage members, agent and gateway as the
two reads, even if another permit applies.

```cedar
// policies.cedar
@id("sentry-triage")
permit(principal in Dekopon::Group::"triage",
       action in [Dekopon::Action::"sentry.issues.list",
                  Dekopon::Action::"sentry.issue.read"],
       resource == Dekopon::Provider::"sentry")
when { context has agent && context.agent == "assistant"
    && context has via && context.via == "dekopon-gatewayd" };

@id("sentry-login")
forbid(principal, action == Dekopon::Action::"secret.use",
       resource == Dekopon::Secret::"drn:secret:sentry/app")
unless { principal in Dekopon::Group::"triage"
      && context has agent && context.agent == "assistant"
      && context has via && context.via == "dekopon-gatewayd"
      && context.provider == "sentry" && context.sink == "httpBearer"
      && context.selection == "default"
      && ["sentry.issues.list", "sentry.issue.read"].contains(context.capability) };
```

Sentry enforces the account's project access. The binding allows queries
under the issue path. The provider rejects links outside the configured
HTTPS host and organization before HTTP and builds fresh requests from
the IDs. Pasted project and environment filters cannot change the settings.
It skips other projects in lists and checks the issue's project before
fetching an event. A named event is fetched without an environment query.
The provider hides it if the returned environment is missing or disagrees.

The component caps bodies at 4,032 KiB to leave 64 KiB for headers within
the broker's 4 MiB response limit. Run
`dekopon-brokerd check --materialized broker.yaml` as the broker user
and compare counts with Sentry before granting wider access.

Code identifiers, relative Ruby and Python paths and release identifiers
can themselves contain names.
The provider shows hexadecimal commits and three-part versions, optionally
prefixed with `package@`. Other release labels may be hidden.
Use the link or issue number if a short ID fails to resolve.

Licensed under Apache-2.0 or MIT, at your option.
