### DeepSeek Harness account switching

Use separate homes for personal and work logins or a first-party API key.
Upgrade to **aisw 0.3.14**, reload the shell hook and install DeepSeek Harness.
Complete each browser login before starting the next one.

```sh
aisw add deepseek personal
aisw add deepseek work
aisw use deepseek work
aisw status --tool deepseek
dsh web --port 0
```

Open tabs keep their original account. Stop the server before switching back
with `aisw use deepseek personal`, then start a fresh `dsh web --port 0`.
For separate API billing, pipe a key from your secret manager to
`aisw add deepseek billing --api-key-stdin`. Removing a profile keeps the
native credentials and history in its Harness home.

### Known DeepSeek limitation

**Confirm the account and billing source before sending a prompt.** In standalone
Harness 0.3.0-rc.4, before aisw imported the profile, DeepSeek returned an
HTTP 202 HTML security challenge instead of JSON for the account lookup.
Sign-in can succeed while account details remain unavailable after restart.

We confirmed that Harness read the expected local credentials when switching
between two signed-in homes and back. We could not independently verify remote
identity or billing after restart. If account details are missing, pause and
[troubleshoot](https://aiswitcher.dev/docs/troubleshooting/#deepseek-harness).
For API keys, check ownership and billing on DeepSeek Platform.
[Findings](https://github.com/burakdede/aisw/issues/336#issuecomment-7838154964)

### Release notices

Interactive launches show a one-time DeepSeek hint. When a newer version is
available, an upgrade command takes priority. Use `brew upgrade aisw` for
Homebrew or `cargo install aisw --locked` for Cargo. For manual binaries,
use the download link.

The CLI checks GitHub in the background at most once a day and shows the
result on a later launch. Nothing installs automatically. Set
`AISW_NO_UPDATE_CHECK=1` to disable network checks or `AISW_NO_HINTS=1` to
also hide feature hints. [Privacy and controls](https://aiswitcher.dev/docs/configuration/#release-notices)

### Also fixed

- A failed multi-tool switch preserves the previous shell environment and active profiles.
- Codex configuration merges accept implicit parent tables ([#329](https://github.com/burakdede/aisw/pull/329)).

[Full comparison](https://github.com/burakdede/aisw/compare/v0.3.13...v0.3.14)
