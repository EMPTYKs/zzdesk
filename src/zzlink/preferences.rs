//! Device-wide ZZLink preference with compatibility migration.
//! Only the canonical global key is written by the new switch. Legacy
//! options are read solely to seed it or respect managed policies.
use super::suite_policy;
use base::config::keys;
use hbb_common::{config::{self, Config, LocalConfig}, ResultType};
use std::sync::Mutex;

pub(crate) const MASTER_KEY: &str = keys::OPTION_ALLOW_ZZLINK_ALL;
pub(crate) const MIGRATE_IPC_KEY: &str = "zzlink-all-migrate-legacy";

#[derive(Clone, Copy)]
pub(crate) enum Feature { Scheduler, Quic, Appflow, ResponsiveQos }

const LEGACY_GLOBAL_KEYS: [&str; 3] = [
    keys::OPTION_ALLOW_ZZLINK_QUIC_EXPERIMENTAL,
    keys::OPTION_ALLOW_ZZLINK_APPFLOW_EXPERIMENTAL,
    keys::OPTION_ALLOW_ZZLINK_RESPONSIVE_QOS,
];
const MANAGED_KEYS: [&str; 5] = [
    MASTER_KEY,
    keys::OPTION_ALLOW_ZZLINK,
    keys::OPTION_ALLOW_ZZLINK_QUIC_EXPERIMENTAL,
    keys::OPTION_ALLOW_ZZLINK_APPFLOW_EXPERIMENTAL,
    keys::OPTION_ALLOW_ZZLINK_RESPONSIVE_QOS,
];

fn legacy_local_enabled() -> bool {
    LocalConfig::get_option(keys::OPTION_ALLOW_ZZLINK) == "Y"
}

fn legacy_global_enabled(get: impl Fn(&str) -> String) -> bool {
    LEGACY_GLOBAL_KEYS.iter().any(|key| get(key) == "Y")
}

fn fixed_master() -> Option<bool> {
    config::OVERWRITE_SETTINGS.read().unwrap().get(MASTER_KEY).map(|v| v == "Y")
}

fn fixed_feature(feature: Feature) -> Option<bool> {
    let key = match feature {
        Feature::Scheduler => {
            return config::OVERWRITE_LOCAL_SETTINGS.read().unwrap()
                .get(keys::OPTION_ALLOW_ZZLINK).map(|v| v == "Y");
        }
        Feature::Quic => keys::OPTION_ALLOW_ZZLINK_QUIC_EXPERIMENTAL,
        Feature::Appflow => keys::OPTION_ALLOW_ZZLINK_APPFLOW_EXPERIMENTAL,
        Feature::ResponsiveQos => keys::OPTION_ALLOW_ZZLINK_RESPONSIVE_QOS,
    };
    config::OVERWRITE_SETTINGS.read().unwrap().get(key).map(|v| v == "Y")
}

fn legacy_forced_on() -> bool {
    [Feature::Scheduler, Feature::Quic, Feature::Appflow, Feature::ResponsiveQos]
        .iter().any(|feature| fixed_feature(*feature) == Some(true))
}

/// One managed suite switch cannot override an administrator's independently
/// fixed legacy component. The effective feature checks below still respect
/// individual fixed-off values and a canonical fixed-off policy.
pub(crate) fn is_fixed() -> bool {
    if config::is_disable_settings() { return true; }
    MANAGED_KEYS.iter().any(|key| {
        config::OVERWRITE_SETTINGS.read().unwrap().contains_key(*key)
            || config::OVERWRITE_LOCAL_SETTINGS.read().unwrap().contains_key(*key)
            || config::OVERWRITE_DISPLAY_SETTINGS.read().unwrap().contains_key(*key)
    })
}

fn requested(get: impl Fn(&str) -> String) -> bool {
    let master = get(MASTER_KEY);
    let old = master.is_empty() && (legacy_local_enabled() || legacy_global_enabled(get));
    suite_policy::master_requested(&master, old, fixed_master(), legacy_forced_on())
}

// Only the device-wide stored feature is written; role/peer capabilities and
// explicit transport/security policies are checked by each existing caller.
pub(crate) fn suite_enabled() -> bool {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    migrate_host_legacy(false);
    requested(|key| crate::ui_interface::get_option(key))
}

pub(crate) fn controller_feature_enabled(feature: Feature) -> bool {
    suite_policy::feature_requested(suite_enabled(), fixed_feature(feature))
}

pub(crate) fn host_feature_enabled(feature: Feature) -> bool {
    migrate_host_legacy(false);
    suite_policy::feature_requested(requested(Config::get_option), fixed_feature(feature))
}

pub(crate) fn option_value() -> String {
    if suite_enabled() { "Y".into() } else { "N".into() }
}

static UPDATE_LOCK: Mutex<()> = Mutex::new(());

/// The authenticated local desktop UI may supply the previously local-only
/// scheduler preference. Only an absent master can be seeded: an explicit
/// N from a concurrent user toggle is never overwritten by this migration.
pub(crate) fn migrate_host_legacy(local_legacy_enabled: bool) {
    if !Config::get_option(MASTER_KEY).is_empty() { return; }
    if !(local_legacy_enabled || legacy_local_enabled() || legacy_global_enabled(Config::get_option)) { return; }
    let _guard = UPDATE_LOCK.lock().unwrap();
    let master = Config::get_option(MASTER_KEY);
    let legacy = local_legacy_enabled || legacy_local_enabled() || legacy_global_enabled(Config::get_option);
    if suite_policy::should_migrate(&master, legacy, is_fixed()) {
        Config::set_option(MASTER_KEY.to_owned(), "Y".to_owned());
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub(crate) fn needs_local_migration(options: &std::collections::HashMap<String, String>) -> bool {
    let master = options.get(MASTER_KEY).map(String::as_str).unwrap_or_default();
    suite_policy::should_migrate(master, legacy_local_enabled(), is_fixed())
}

/// Single-key write; never translate OFF to an empty string (legacy fallback).
pub(crate) fn set_host_option(value: String) -> ResultType<()> {
    let _guard = UPDATE_LOCK.lock().unwrap();
    if !suite_policy::valid_master_write(&value, is_fixed()) {
        hbb_common::bail!("ZZLink preference is fixed or invalid");
    }
    Config::set_option(MASTER_KEY.to_owned(), value.clone());
    if Config::get_option(MASTER_KEY) != value {
        hbb_common::bail!("ZZLink preference was not saved");
    }
    Ok(())
}
