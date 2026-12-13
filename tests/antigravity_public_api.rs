use aisw::auth::antigravity;
use aisw::config::{ConfigStore, CredentialBackend};
use aisw::profile::ProfileStore;
use std::path::Path;

#[test]
fn oauth_helpers_accept_the_published_arguments() {
    type AddOAuth = fn(
        &ProfileStore,
        &ConfigStore,
        &str,
        Option<String>,
        &Path,
        CredentialBackend,
    ) -> anyhow::Result<()>;
    let _: AddOAuth = antigravity::add_oauth_with_backend;
    let home = tempfile::tempdir().unwrap();
    antigravity::restore_live_state_after_oauth_add(None, home.path()).unwrap();
    assert_eq!(home.path().read_dir().unwrap().count(), 0);
}
