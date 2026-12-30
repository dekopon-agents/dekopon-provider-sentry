# Sentry for Dekopon

With `sentry`, a [Dekopon](https://github.com/dekopon-agents/dekopon) agent can list unresolved errors
in one project and environment and open one to find the failing code.
The provider hides the error message, which can hold personal data.

```sh
sentry issues --since 24h
sentry issue APP-1A
```

If a short ID fails, use the issue number or a quoted link.
To help the agent trace errors to source, copy [`skills/sentry`](skills/sentry)
beside your `catalog.yaml` and add `sentry` to the agent's `skills:`.

## Try the config

[`examples/triage`](examples/triage) grants both commands to one group on one agent. With
[`dekopon-brokerd`](https://github.com/dekopon-agents/dekopon/releases) and OpenSSL on your path,
this checks them with a made-up token and sends nothing to Sentry.

```sh
git clone --depth 1 https://github.com/dekopon-agents/dekopon-provider-sentry
cd dekopon-provider-sentry
curl -fsSLO https://github.com/dekopon-agents/dekopon-provider-sentry/releases/latest/download/sentry-provider.wasm
sh examples/triage/check.sh
```

It ends in `ok`.

## Use your own

1. **Make a token in Sentry.** In **Organization Settings →
   [Service Accounts](https://docs.sentry.io/organization/service-accounts/)**, choose **New Service
   Account** and **Specific projects**. Pick one project. Set **Issue & Event** to **Read**
   (`event:read`) and everything else to **No Access**. Save and choose **Create Token**.
2. **Give the token to the broker alone.** Put just the raw token in a broker-owned regular file
   (0600 in a 0700 directory). Mount it read-only at the path in `secret-map.yaml`.
3. **Merge the grants** from [`broker.yaml`](examples/triage/broker.yaml),
   [`secret-map.yaml`](examples/triage/secret-map.yaml) and
   [`policies.cedar`](examples/triage/policies.cedar) into your broker's files for an agent your
   group already uses. Use your own agent, group and gateway names in both YAML and Cedar.
   Keep your socket, gateway UID, attestor namespaces and subject mappings.
   Set the secret map's mode to 0600.
4. **Name your project.** Replace the hostname and organization slug in both YAML files.
   Use your organization's own hostname for `apiHost` so pasted links match.
   Use the numeric `projectId` and exact `environment` name.
5. **[Install](https://dekopon-agents.github.io/providers/ship/#install)
   `ghcr.io/dekopon-agents/provider-sentry` by its digest** in your provider set (`providers.yaml`).
   In `broker.yaml`, replace `providers:` with
   `providerSet: {lockPath: providers.lock.yaml, storePath: store}`.
   Run as the broker user in its private config directory. Sync removes providers
   omitted from `providers.yaml`.

   ```sh
   dekopon-brokerd check --materialized broker.yaml --provider-set providers.yaml --store check-store &&
   dekopon-brokerd provider sync --provider-set providers.yaml --lock-file providers.lock.yaml --store store
   ```

   If you switched from `providers:` to `providerSet`, restart the broker after sync.
   Then compare the list with Sentry before widening access.

## What it leaves open

- File, function and release names can reveal people's names.
- Whoever caused an error can steer the agent through the text it sees.

## Licence

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), as you choose.

Report a security hole
[privately, in the main repository](https://github.com/dekopon-agents/dekopon/security/advisories/new),
not in a public issue.
