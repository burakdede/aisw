# Check release availability outside the command path

## Status

Accepted for #339 in v0.3.14.

## Context

Users want update guidance without waiting for GitHub or changing automation.
Earlier versions promised zero CLI network requests.

## Decision

Allow a daily system curl HEAD request to the fixed public GitHub latest-release
URL on interactive launches. Ignore curl configuration and inherited environment
variables. Parse only the project's stable release redirect and construct the
upgrade instructions locally. Keep credentials and prompts out of this process.
Allow users to disable it with `AISW_NO_UPDATE_CHECK=1`.

## Consequences

GitHub sees the connection IP address and curl user agent. Offline systems,
systems without curl and networks that require proxy variables may miss updates.
A later launch shows a cached result. No installer is run automatically.
