# Link DeepSeek Harness homes by credential fingerprint

## Status

Accepted for #336 in v0.3.14. Remote account verification remains a known limitation.

## Context

Harness stores browser grants, API keys and private server sessions in one
YAML document. Replacing that file can restore unrelated sessions or change
the payer. An isolated path alone cannot detect a different login in that path.

## Decision

Use a separate native home per account. The browser flow writes its grant.
API onboarding creates a private, versioned credential file exclusively.
Use serde_yaml_ng to parse native YAML without executing Harness plugins.
Keep only the absolute path and a credential-type-specific SHA-256 digest
in the aisw profile. Recheck both before switching and launching through the hook.
Share the existing switch lock, context preflight and atomic config update.

## Consequences

The shell exports only DSH_HOME. A new process picks up its own history and
settings. Removal and restore affect the link, leaving the native state intact.
Changed credentials require relinking. Offline checks cannot establish remote
validity or account identity. Unknown routing overrides must stop activation.
