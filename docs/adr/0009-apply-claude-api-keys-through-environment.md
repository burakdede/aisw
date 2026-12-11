# Apply Claude API keys through the environment

## Status

Accepted.

## Context

Signed Claude Code 2.1.266 and 2.1.345 ignore AISW's saved `apiKey` field in `.credentials.json`. Both consume the documented `ANTHROPIC_API_KEY` variable, verified with offline readers and synthetic loopback requests. Matching the ignored file is insufficient evidence of activation.

## Decision

Retain managed profile formats and use the existing shell integration to export the selected API key, in either state mode and with either managed backend. Buffer exports until activation commits. Do not copy API profiles into live credential files or modify settings. Normal direct use records selection and explains the parent-shell requirement. Status and verify compare the inherited environment, including known higher-priority token/provider overrides.

Track ownership of the exported value with `AISW_CLAUDE_API_KEY_SHA256`. An OAuth switch clears the API key only if its digest still matches. Preserve externally supplied credentials and reject conflicting activation with an actionable diagnostic. Keep existing OAuth file/Keychain adapters.

## Consequences

Existing profiles remain usable without a storage migration. Keyring profiles gain no new persistent plaintext runtime copy. Exported keys are sensitive and inherited by child processes; shell integration or explicit evaluation is required. A settings helper was rejected because it adds command execution, caching and configuration ownership. Settings-based keys would add persistent plaintext. Managed policy, helper settings and interactive API-key approval remain upstream controls; AISW's environment check does not certify a paid provider session.

Primary reference, checked 2026-12-11: [Claude authentication precedence](https://code.claude.com/docs/en/authentication#authentication-precedence).
