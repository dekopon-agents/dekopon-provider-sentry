# Guidance for coding agents

This repository builds one Wasm component that reads Sentry for a Dekopon agent. Core's [boundaries](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#boundaries-that-must-survive), [Rust guidelines](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#rust-guidelines) and [comments](https://github.com/dekopon-agents/dekopon/blob/main/AGENTS.md#comments) apply.

- It only reads. The guest never sets a credential: the broker adds it after checking the destination.
- People's names, addresses, form contents and tokens in an event are never printed, in errors neither.
- Tests use made-up events and credentials.

The shared [provider-workflows](https://github.com/dekopon-agents/provider-workflows) job is `ci / validate`. Clone it as a sibling and run its `build.sh`. No `CHANGELOG.md` change in a feature pull request: the commit has one `Changelog:` trailer for each entry a user would notice. Pull requests never push to main.
