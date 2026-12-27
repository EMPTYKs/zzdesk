use super::*;

const RECORD: &str = "reg_recovery";
const SETTING: &str = "ipc-recovery-test-setting";
const TIMEOUT_MS: u64 = 1_000;

fn assert_synced(record: Option<&str>) {
    for cfg in [Config2::get(), config::load_path(Config2::file())] {
        assert_eq!(cfg.options.get(RECORD).map(String::as_str), record);
        assert_eq!(cfg.options[SETTING], "gui");
    }
}

async fn check_writes(client: &mut ConnectionTmpl<ConnClient>, base: &Config2) -> ResultType<()> {
    for supplied in [None, Some(""), Some("active"), Some("old")] {
        let mut cfg = base.clone();
        if let Some(value) = supplied {
            cfg.options.insert(RECORD.into(), value.into());
        }
        let options = Data::Options(Some(cfg.options.clone()));
        let full = Data::SyncConfig(Some((Config::get(), cfg).into()));
        for host in [Some("active"), None] {
            Config::set_option(RECORD.into(), host.unwrap_or_default().into());
            for request in [&options, &full] {
                Config::set_option(SETTING.into(), "local".into());
                client.send(request).await?;
                let reply = client.next_timeout(TIMEOUT_MS).await?;
                assert!(matches!(
                    (request, reply),
                    (Data::Options(_), Some(Data::Options(None)))
                        | (Data::SyncConfig(_), Some(Data::SyncConfig(None)))
                ));
                assert_synced(host);
            }
        }
    }
    Ok(())
}

async fn read_default_profile(client: &mut ConnectionTmpl<ConnClient>) -> ResultType<config::DefaultServerProfile> {
    let key = config::DEFAULT_SERVER_OVERRIDE_OPTION;
    client.send(&Data::Config((key.into(), None))).await?;
    let Some(Data::Config((name, Some(json)))) = client.next_timeout(TIMEOUT_MS).await? else {
        bail!("expected default server profile")
    };
    assert_eq!(name, key);
    Ok(serde_json::from_str(&json)?)
}

async fn write_default_profile(client: &mut ConnectionTmpl<ConnClient>, host: &str) -> ResultType<config::DefaultServerProfile> {
    let key = config::DEFAULT_SERVER_OVERRIDE_OPTION;
    client.send(&Data::Config((key.into(), Some(host.into())))).await?;
    let Some(Data::Config((name, Some(json)))) = client.next_timeout(TIMEOUT_MS).await? else {
        bail!("expected default server profile acknowledgement")
    };
    assert_eq!(name, key);
    let profile:config::DefaultServerProfile = serde_json::from_str(&json)?;
    assert_eq!(read_default_profile(client).await?, profile);
    Ok(profile)
}

fn assert_default_profile_persisted(profile: &config::DefaultServerProfile, options: &HashMap<String, String>) {
    assert_eq!(&Config::get_default_server_profile(), profile);
    for cfg in [Config2::get(), config::load_path(Config2::file())] {
        assert_eq!(&cfg.options, options);
        let json = serde_json::to_value(cfg).unwrap();
        assert_eq!(json["default_server_host"].as_str().unwrap_or_default(), profile.host);
        assert_eq!(json["default_server_revision"].as_u64(), Some(profile.revision));
    }
}

#[cfg(feature = "flutter")]
async fn ffi_default_profile(installed: bool) -> ResultType<String> {
    Ok(tokio::task::spawn_blocking(move || {
        DEFAULT_SERVER_SERVICE_PRESENT_TEST.with(|state| {
            let previous = state.replace(Some(installed));
            let value = crate::flutter_ffi::main_get_option(config::DEFAULT_SERVER_OVERRIDE_OPTION.into());
            state.set(previous);
            value
        })
    }).await?)
}

/// A real framed request over the existing isolated protected IPC listener.
/// These peers return deliberately bad read acknowledgements and cannot
/// modify the actual fixture config, much less the user's normal profile.
#[cfg(feature = "flutter")]
async fn check_default_read_failures() -> ResultType<()> {
    const UNAVAILABLE: &str = "!zzdesk-default-service-unavailable";
    let key = config::DEFAULT_SERVER_OVERRIDE_OPTION;
    let before = Config::get_default_server_profile();
    let before_options = Config2::get().options;
    assert!(before.revision > 1);
    let stale = config::DefaultServerProfile { host: "older.invalid".into(), revision: before.revision - 1 };
    let invalid = config::DefaultServerProfile { host: "invalid.invalid".into(), revision: 0 };
    // Older service sends the generic Config(None); malformed and wrong key,
    // invalid revision, stale validated profile, close without reply are all
    // failures. An existing but incompatible daemon must never fall back.
    let cases = [
        (true, Some(Data::Config((key.into(), None)))),
        (false, Some(Data::Config((key.into(), None)))),
        (true, Some(Data::Config((key.into(), Some("not-json".into()))))),
        (true, Some(Data::Config(("wrong-key".into(), Some(serde_json::to_string(&before)?))))),
        (true, Some(Data::Config((key.into(), Some(serde_json::to_string(&invalid)?))))),
        (true, Some(Data::Config((key.into(), Some(serde_json::to_string(&stale)?))))),
        (true, Some(Data::SecurityConfigError("denied".into()))),
        (true, None),
    ];
    // FILE_FLAG_FIRST_PIPE_INSTANCE can fail while an accepted handler from
    // the previous fixture listener is still closing. Wait only on this
    // random APP_NAME fixture path, for at most two seconds. Never alter its
    // DACL, credentials, or production listener rules.
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut incoming = loop {
        match new_listener("").await {
            Ok(listener) => break listener,
            Err(error) if error.downcast_ref::<std::io::Error>().and_then(std::io::Error::raw_os_error) == Some(5)
                && tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            Err(error) => return Err(error.context("isolated fixture pipe recreation after original host shutdown")),
        }
    };
    let installed_cases: Vec<_> = cases.iter().map(|(installed, _)| *installed).collect();
    // A single listener owns all negative cases. No re-binding between
    // messages, and every client still uses the real FFI and protected open.
    let host = tokio::spawn(async move {
        for (_, reply) in cases {
            let stream = incoming.next().await.ok_or_else(|| hbb_common::anyhow::anyhow!("isolated fixture listener closed"))??;
            let mut connection = Connection::new(stream);
            assert!(authorize_windows_main_ipc_connection(&connection, ""));
            assert!(matches!(connection.next_timeout(TIMEOUT_MS).await?, Some(Data::Config((name, None))) if name == key));
            if let Some(response) = reply { connection.send(&response).await?; }
        }
        ResultType::<()>::Ok(())
    });
    for (index, installed) in installed_cases.into_iter().enumerate() {
        assert_eq!(ffi_default_profile(installed).await?, UNAVAILABLE, "invalid profile ACK fixture case {index}");
        assert_default_profile_persisted(&before, &before_options);
    }
    host.await??;
    eprintln!("isolated default-server FFI: all invalid ACK cases rejected");
    // This isolated APP_NAME listener is now absent; exercise actual FFI
    // reads under installed and unequivocally portable semantics separately.
    assert_eq!(ffi_default_profile(true).await?, UNAVAILABLE);
    assert_eq!(ffi_default_profile(false).await?, before.host);
    // Auth failures and timeouts never gain an endpoint-absence marker,
    // even for a caller whose executable is not installed.
    DEFAULT_SERVER_SERVICE_PRESENT_TEST.with(|state| {
        let old = state.replace(Some(false));
        for kind in [std::io::ErrorKind::PermissionDenied, std::io::ErrorKind::TimedOut, std::io::ErrorKind::ConnectionRefused] {
            let error = tag_endpoint_open_error(std::io::Error::from(kind));
            assert!(!can_use_local_default_server(&error));
        }
        let missing = tag_endpoint_open_error(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(can_use_local_default_server(&missing));
        state.set(Some(true));
        assert!(!can_use_local_default_server(&missing));
        state.set(old);
    });
    assert_default_profile_persisted(&before, &before_options);
    assert_eq!(crate::flutter_ffi::main_get_option(config::DEFAULT_SERVER_BUILTIN_OPTION.into()), config::RENDEZVOUS_SERVERS[0]);
    Ok(())
}

/// Run inside the existing single isolated APP_NAME IPC fixture. The fictional
/// self-host always wins, preventing network discovery/restart on profile edit.
async fn check_default_profile(client: &mut ConnectionTmpl<ConnClient>) -> ResultType<()> {
    let before_options = Config::get_options();
    for (key, value) in [
        ("custom-rendezvous-server", "self-host.invalid"),
        ("relay-server", "relay.invalid"),
        ("api-server", "https://api.invalid"),
        ("key", "synthetic-custom-public-pin"),
    ] {
        Config::set_option(key.into(), value.into());
    }
    let expected_options = Config2::get().options;
    assert_eq!(Config::get_rendezvous_servers(), vec!["self-host.invalid".to_owned()]);
    let initial = read_default_profile(client).await?;
    let changed = write_default_profile(client, "default.example").await?;
    assert_eq!(changed.host, "default.example");
    assert!(changed.revision > initial.revision);
    #[cfg(feature = "flutter")]
    {
        assert_eq!(ffi_default_profile(true).await?, changed.host);
        eprintln!("isolated default-server FFI: valid host override acknowledged");
    }
    assert_default_profile_persisted(&changed, &expected_options);
    assert_eq!(Config::get_rendezvous_servers(), vec!["self-host.invalid".to_owned()]);
    let stale = Config2::get();

    client.send(&Data::Config((config::DEFAULT_SERVER_OVERRIDE_OPTION.into(), Some("https://invalid.example/path".into())))).await?;
    assert!(matches!(client.next_timeout(TIMEOUT_MS).await?, Some(Data::SecurityConfigError(_))));
    assert_eq!(read_default_profile(client).await?, changed);
    assert_default_profile_persisted(&changed, &expected_options);

    let reset = write_default_profile(client, "").await?;
    assert!(reset.host.is_empty());
    assert!(reset.revision > changed.revision);
    assert_default_profile_persisted(&reset, &expected_options);
    client.send(&Data::SyncConfig(Some((Config::get(), stale).into()))).await?;
    assert!(matches!(client.next_timeout(TIMEOUT_MS).await?, Some(Data::SyncConfig(None))));
    assert_eq!(read_default_profile(client).await?, reset);
    #[cfg(feature = "flutter")]
    {
        assert_eq!(ffi_default_profile(true).await?, reset.host);
        eprintln!("isolated default-server FFI: valid builtin reset acknowledged");
    }
    assert_default_profile_persisted(&reset, &expected_options);
    assert_eq!(Config::get_rendezvous_servers(), vec!["self-host.invalid".to_owned()]);

    for key in ["custom-rendezvous-server", "relay-server", "api-server", "key"] {
        Config::set_option(key.into(), before_options.get(key).cloned().unwrap_or_default());
    }
    Ok(())
}

pub(crate) async fn ipc_preserves_reg_recovery() -> ResultType<()> {
    let listener = tokio::spawn(start_with_listener("", new_listener("").await.map_err(|e| e.context("isolated original host listener"))?));
    let mut client = connect(TIMEOUT_MS, "").await.map_err(|e| e.context("isolated original protected host connection"))?;
    crate::common::set_server_running(true);
    Config::set_option(RECORD.into(), "active".into());
    let mut options = get_options_(TIMEOUT_MS).await?;
    options.insert(SETTING.into(), "gui".into());
    tokio::task::spawn_blocking(move || set_options(options)).await??;
    client.send(&Data::SyncConfig(None)).await?;
    let Some(Data::SyncConfig(Some(configs))) = client.next_timeout(TIMEOUT_MS).await? else {
        bail!("expected full configuration");
    };
    let (config, snapshot) = *configs;
    assert!(!snapshot.options.contains_key(RECORD));
    for hosting in [true, false] {
        crate::common::set_server_running(hosting);
        let expected = (hosting || crate::platform::is_root()).then_some("active");
        assert!(!get_options_(TIMEOUT_MS).await?.contains_key(RECORD));
        assert_synced(expected);
        Config::set_option(RECORD.into(), "active".into());
        Config::set_option(SETTING.into(), "local".into());
        crate::trusted_devices::config::sync_config(config.clone(), snapshot.clone())?;
        assert_synced(expected);
    }
    check_writes(&mut client, &snapshot).await?;
    Config::set_option(RECORD.into(), String::new());
    Config::set_option(SETTING.into(), String::new());
    check_default_profile(&mut client).await.map_err(|e| e.context("isolated original host profile checks"))?;
    drop(client);
    // Give the accepted host task a chance to observe EOF before taking its
    // listener down. The fixture retry below handles any remaining short race.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    listener.abort();
    let _ = listener.await;
    #[cfg(feature = "flutter")]
    check_default_read_failures().await?;
    Ok(())
}
