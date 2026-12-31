//! Pure policy for the single ZZLink preference; no IO or transport effects.
// The legacy WebRTC relay-handover switch is intentionally not an input.

pub(crate) fn master_requested(
    master: &str,
    legacy_any_enabled: bool,
    fixed_master: Option<bool>,
    legacy_forced_on: bool,
) -> bool {
    // Managed canonical policy takes precedence. A mandatory older policy
    // may keep the suite on, but a legacy fixed-off feature stays prohibited.
    if let Some(fixed) = fixed_master {
        return fixed;
    }
    if legacy_forced_on {
        return true;
    }
    match master {
        "Y" => true,
        "N" => false,
        "" => legacy_any_enabled,
        _ => false, // malformed persisted/preset value must not enable a route
    }
}

pub(crate) fn feature_requested(master: bool, fixed_feature: Option<bool>) -> bool {
    master && fixed_feature != Some(false)
}

// The only automatic persistent migration is unset -> Y when an older
// enabled preference exists. Never persist N early in a host process that
// has not yet received the controller's legacy local preference.
pub(crate) fn should_migrate(master: &str, legacy_any_enabled: bool, fixed: bool) -> bool {
    master.is_empty() && legacy_any_enabled && !fixed
}

// An explicit N is required: empty must keep its migration meaning.
pub(crate) fn valid_master_write(value: &str, fixed: bool) -> bool {
    !fixed && matches!(value, "Y" | "N")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_four_legacy_flags_and_explicit_override() {
        for mask in 0..16u8 {
            let legacy = (0..4).any(|i| mask & (1 << i) != 0);
            assert_eq!(master_requested("", legacy, None, false), mask != 0);
            assert!(master_requested("Y", legacy, None, false));
            assert!(!master_requested("N", legacy, None, false));
            assert!(!master_requested("true", legacy, None, false));
            for enabled in [false, true] {
                assert_eq!(feature_requested(enabled, None), enabled);
                assert!(!feature_requested(enabled, Some(false)));
            }
        }
    }

    #[test]
    fn managed_canonical_and_component_constraints() {
        assert!(!master_requested("Y", true, Some(false), true));
        assert!(master_requested("N", false, Some(true), false));
        assert!(master_requested("N", false, None, true));
        assert!(!feature_requested(true, Some(false)));
        assert!(feature_requested(true, Some(true)));
    }

    #[test]
    fn migrate_once_without_overwriting_explicit_off() {
        assert!(should_migrate("", true, false));
        assert!(!should_migrate("", false, false));
        assert!(!should_migrate("N", true, false));
        assert!(!should_migrate("Y", true, false));
        assert!(!should_migrate("", true, true));
        assert!(!should_migrate("bad", true, false));
    }

    #[test]
    fn only_explicit_y_or_n_writes_and_no_fixed_writes() {
        for value in ["", "Y", "N", "true", "0"] {
            assert_eq!(valid_master_write(value, false), matches!(value, "Y" | "N"));
            assert!(!valid_master_write(value, true));
        }
    }
}
