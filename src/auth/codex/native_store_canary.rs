#[cfg(target_os = "macos")]
fn read_owned_native(service: &str, account: &str) -> Option<Vec<u8>> {
    use security_framework::os::macos::keychain::SecKeychain;
    let enabled = SecKeychain::user_interaction_allowed().expect("native UI state unavailable");
    let _guard = enabled
        .then(SecKeychain::disable_user_interaction)
        .transpose()
        .expect("native UI control failed");
    match keyring::Entry::new(service, account).and_then(|entry| entry.get_password()) {
        Ok(value) => Some(value.into_bytes()),
        Err(keyring::Error::NoEntry) => None,
        Err(_) => panic!("owned native API read failed"),
    }
}

#[test]
#[ignore = "requires the opt-in disposable hosted-runner storage experiment"]
fn native_store_interoperability_probe() {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use std::process::{Command, Output, Stdio};

    assert!(
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true"),
        "hosted runner required"
    );
    assert!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted"),
        "disposable hosted runner required"
    );
    assert!(
        std::env::var("AISW_ENABLE_REAL_CREDENTIAL_STORE_CANARY").as_deref() == Ok("1"),
        "native-store opt-in required"
    );
    assert!(
        std::env::var_os("AISW_KEYRING_TEST_DIR").is_none(),
        "fake transport must be absent"
    );
    let root = std::path::PathBuf::from(
        std::env::var_os("AISW_CODEX_INTEROP_ROOT").expect("disposable root required"),
    )
    .canonicalize()
    .unwrap();
    assert!(
        std::fs::read(root.join("interop-marker")).unwrap() == b"aisw-codex-native-interop-v1\n",
        "disposable marker required"
    );
    let home = std::path::PathBuf::from(
        std::env::var_os("CODEX_HOME").expect("isolated Codex home required"),
    )
    .canonicalize()
    .unwrap();
    let binary = std::path::PathBuf::from(
        std::env::var_os("AISW_CODEX_INTEROP_BINARY").expect("verified Codex binary required"),
    )
    .canonicalize()
    .unwrap();
    assert!(
        home.starts_with(&root) && home != root,
        "Codex home must be disposable"
    );
    assert!(
        binary.starts_with(root.parent().unwrap().join("bin")),
        "binary must be in the acquired executable directory"
    );
    let upgrade = std::env::var_os("AISW_CODEX_INTEROP_UPGRADE_BINARY").map(|path| {
        let path = std::path::PathBuf::from(path).canonicalize().unwrap();
        assert!(
            path != binary && path.starts_with(root.parent().unwrap().join("bin")),
            "paired binary must be a distinct acquired executable"
        );
        path
    });
    assert!(
        !home.join("auth.json").exists(),
        "native fixture must start without plaintext auth"
    );
    let digest = format!("{:x}", Sha256::digest(home.to_string_lossy().as_bytes()));
    let (service, account) = if cfg!(windows) {
        ("codex", format!("secrets|{}", &digest[..16]))
    } else {
        ("Codex Auth", format!("cli|{}", &digest[..16]))
    };
    let encrypted = home.join("secrets/codex_auth.age");
    assert!(!encrypted.exists(), "encrypted fixture must start empty");
    let stage = |name: &str| {
        std::fs::write(root.join("interop-stage"), name).expect("could not record probe stage");
    };
    #[cfg(target_os = "macos")]
    let owned_runtime = std::env::var("AISW_CODEX_PREAUTHORIZE_OWNED_ENTRY").as_deref() == Ok("1");
    let read = || {
        #[cfg(target_os = "macos")]
        if owned_runtime {
            return read_owned_native(service, &account);
        }
        super::super::system_keyring::read_generic_password(service, Some(&account))
            .expect("AISW native read failed")
    };
    stage("initial-native-read");
    assert!(
        read().is_none(),
        "refuse to overwrite an existing native entry"
    );

    struct OwnedEntry<'a> {
        service: &'a str,
        account: &'a str,
    }
    impl Drop for OwnedEntry<'_> {
        fn drop(&mut self) {
            let _ =
                super::super::system_keyring::delete_generic_password(self.service, self.account);
        }
    }
    let _owned_entry = OwnedEntry {
        service,
        account: &account,
    };
    let invoke_for = |executable: &std::path::Path, args: &[&str], input: Option<&str>| -> Output {
        let mut child = Command::new(executable)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("Codex could not start");
        if let Some(input) = input {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(input.as_bytes())
                .expect("Codex stdin failed");
        } else {
            drop(child.stdin.take());
        }
        child.wait_with_output().expect("Codex could not finish")
    };
    let invoke = |args: &[&str], input: Option<&str>| invoke_for(&binary, args, input);
    let selected_for = |executable: &std::path::Path, marker: &str| {
        let output = invoke_for(executable, &["login", "status"], None);
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        output.status.success()
            && text.lines().any(|line| {
                (line.starts_with("API key configured - ")
                    || line.starts_with("Logged in using an API key - "))
                    && line.contains(marker)
            })
    };
    let selected = |marker: &str| selected_for(&binary, marker);
    let key_a = "sk-aaaaaaa-synthetic-aaaaaaaa";
    let key_b = "sk-bbbbbbb-synthetic-bbbbbbbb";
    #[cfg(target_os = "macos")]
    if owned_runtime {
        stage("initialize-owned-entry");
        let current = std::env::current_exe().unwrap();
        let mut command = Command::new("/usr/bin/security");
        command.args([
            "add-generic-password",
            "-s",
            service,
            "-a",
            &account,
            "-T",
            "",
        ]);
        for app in [current.as_path(), binary.as_path()] {
            command.arg("-T").arg(app);
        }
        let mut child = command
            .arg("-w")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("owned native entry initialization could not start");
        let mut secret = serde_json::to_vec(&serde_json::json!({"OPENAI_API_KEY":key_a})).unwrap();
        secret.push(b'\n');
        child.stdin.take().unwrap().write_all(&secret).unwrap();
        assert!(
            child.wait_with_output().unwrap().status.success(),
            "owned native entry initialization failed"
        );
    }
    stage("login-a");
    assert!(
        invoke(&["login", "--with-api-key"], Some(key_a))
            .status
            .success(),
        "Codex native login A failed"
    );
    stage("select-a");
    assert!(selected("aaaaa"), "Codex did not select A");
    #[cfg(target_os = "macos")]
    {
        use security_framework::os::macos::keychain::SecKeychain;
        stage("native-library-read");
        let control = (|| {
            let enabled = SecKeychain::user_interaction_allowed().map_err(|_| ())?;
            let lock = enabled
                .then(SecKeychain::disable_user_interaction)
                .transpose()
                .map_err(|_| ())?;
            let result =
                keyring::Entry::new(service, &account).and_then(|entry| entry.get_password());
            drop(lock);
            let outcome = match result {
                Ok(value)
                    if super::api_key_from_auth_bytes(value.as_bytes())
                        .ok()
                        .flatten()
                        .as_deref()
                        == Some(key_a) =>
                {
                    ("readable", None)
                }
                Ok(_) => ("wrong-value", None),
                Err(keyring::Error::NoEntry) => ("no-entry", None),
                Err(
                    keyring::Error::PlatformFailure(error) | keyring::Error::NoStorageAccess(error),
                ) => {
                    let code = error
                        .downcast_ref::<security_framework::base::Error>()
                        .map(|error| error.code());
                    (
                        if code == Some(-25308) {
                            "interaction-required"
                        } else {
                            "native-access-error"
                        },
                        code,
                    )
                }
                Err(_) => ("native-access-error", None),
            };
            Ok::<_, ()>(outcome)
        })()
        .unwrap_or(("ui-control-unavailable", None));
        std::fs::write(
            root.join("interop-native-control"),
            serde_json::to_vec(&serde_json::json!({"status":control.0,"osStatus":control.1}))
                .unwrap(),
        )
        .expect("could not record native control");
    }
    stage("snapshot-a");
    let snapshot = read().expect("AISW could not see Codex native entry A");
    assert!(!snapshot.is_empty(), "empty native snapshot");
    let ciphertext = if cfg!(windows) {
        Some(std::fs::read(&encrypted).expect("encrypted auth snapshot missing"))
    } else {
        None
    };
    if let Some(upgrade) = &upgrade {
        stage("upgrade-read-a");
        assert!(
            selected_for(upgrade, "aaaaa"),
            "paired Codex did not select A"
        );
        stage("upgrade-login-b");
        assert!(
            invoke_for(upgrade, &["login", "--with-api-key"], Some(key_b))
                .status
                .success(),
            "paired Codex could not replace native credentials"
        );
        stage("upgrade-read-b");
        assert!(
            selected("bbbbb"),
            "primary Codex did not select paired write B"
        );
    }
    stage("login-b");
    assert!(
        invoke(&["login", "--with-api-key"], Some(key_b))
            .status
            .success(),
        "Codex native login B failed"
    );
    stage("select-b");
    assert!(selected("bbbbb"), "Codex did not select B");
    stage("read-b");
    let current = read().expect("AISW could not see native entry B");
    if !cfg!(windows) {
        assert!(
            super::api_key_from_auth_bytes(&current).unwrap().as_deref() == Some(key_b),
            "AISW read stale native auth after Codex replacement"
        );
    }
    stage("replace-native");
    super::super::system_keyring::upsert_generic_password(
        service,
        &account,
        b"aisw-invalid-synthetic-native-value",
    )
    .expect("AISW could not replace the owned native entry");
    stage("check-replacement");
    assert!(
        !selected("bbbbb"),
        "Codex ignored the native entry written by AISW"
    );
    stage("restore-a");
    super::super::system_keyring::upsert_generic_password(service, &account, &snapshot)
        .expect("AISW could not restore native snapshot A");
    if let Some(ciphertext) = ciphertext {
        std::fs::write(&encrypted, ciphertext).expect("encrypted snapshot restore failed");
        super::super::files::set_permissions_600(&encrypted).unwrap();
    }
    stage("select-restored-a");
    assert!(
        selected("aaaaa"),
        "Codex did not select the snapshot restored by AISW"
    );
    if let Some(upgrade) = &upgrade {
        stage("upgrade-restored-read-a");
        assert!(
            selected_for(upgrade, "aaaaa"),
            "paired Codex did not select restored native snapshot A"
        );
        std::fs::write(root.join("interop-upgrade-verified"), "passed").unwrap();
    }
    assert!(
        !home.join("auth.json").exists(),
        "native round trip left plaintext auth"
    );
    stage("logout");
    assert!(
        invoke(&["logout"], None).status.success(),
        "Codex logout failed"
    );
    stage("cleanup");
    super::super::system_keyring::delete_generic_password(service, &account)
        .expect("AISW owned native cleanup failed");
    assert!(read().is_none(), "owned native entry was not removed");
    stage("complete");
}
