# Follow the active Antigravity OAuth session

## Status

Accepted.

## Context

The [Google sign-in guide](https://antigravity.google/docs/install/?tab=cli)
describes shared credentials but does not specify their storage names. In
[#316](https://github.com/burakdede/aisw/issues/316), the legacy and unified
stores could contain different accounts. Writing and verifying the legacy
entry could succeed while a new agy process used the unified account.

## Decision

Resolve one keyring account and its matching fallback file using the
[observed session rules](../supported-tools.md#antigravity-cli). Treat a saved
built-in account name as capture history. Pin the target for rollback and
check the effective credential before activation. Never search the other
session for a missing token or update both accounts on switch.

## Consequences

Existing profiles need no migration. An unknown agy version with a session
marker prevents an OAuth switch. Interactive login can change the marker,
so restoration covers both stores. Gemini must leave the marker alone.

When upgrading agy, use disposable credentials with different expiries in
each store. Compare a fresh `agy models` authentication log against the
selected identity before and after a switch, with and without the marker
and override. Local agreement cannot establish server-side token validity.
