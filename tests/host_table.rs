use langspan::install::{HOST_TABLE, Vendor, display_name};

#[test]
fn each_id_names_its_own_vendor() {
    let pairs = [
        ("claude-code", Vendor::ClaudeCode),
        ("codex", Vendor::Codex),
        ("antigravity", Vendor::Antigravity),
    ];
    for (id, vendor) in pairs {
        assert_eq!(Vendor::from_name(id), Some(vendor), "{id}");
        assert_eq!(vendor.name(), id, "{vendor:?}");
    }
    assert_eq!(Vendor::ClaudeCode.display_name(), "Claude Code");
    assert_eq!(Vendor::Codex.display_name(), "Codex");
    assert_eq!(Vendor::from_name("grok"), None);
}

#[test]
fn gemini_cli_no_longer_resolves() {
    assert_eq!(display_name("gemini-cli"), None);
    assert_eq!(display_name("gemini"), None);
    assert!(HOST_TABLE.iter().all(|row| !row.id.contains("gemini")));
}

#[test]
fn a_host_whose_support_was_removed_is_refused_by_name_in_one_sentence() {
    for name in ["cursor", "hermes"] {
        assert_eq!(Vendor::from_name(name), None);
        assert_eq!(display_name(name), None);
        let said = Vendor::named(name).unwrap_err();
        assert_eq!(said.lines().count(), 1, "{said}");
        assert!(
            said.contains(" support was removed; ")
                && said.contains(&format!("`langspan uninstall --hosts {name} --apply`")),
            "{said}"
        );
    }
}

#[test]
fn each_id_appears_once_across_the_derived_tables() {
    let ids: Vec<_> = HOST_TABLE.iter().map(|row| row.id).collect();
    for id in &ids {
        assert_eq!(ids.iter().filter(|other| *other == id).count(), 1, "{id}");
        assert!(display_name(id).is_some(), "{id}");
    }
    for vendor in Vendor::EVERY {
        assert_eq!(
            ids.iter().filter(|id| **id == vendor.name()).count(),
            1,
            "{vendor:?}"
        );
        assert_eq!(Vendor::from_name(vendor.name()), Some(vendor));
        assert_eq!(display_name(vendor.name()), Some(vendor.display_name()));
    }
    let every: Vec<_> = Vendor::EVERY.iter().map(|v| v.name()).collect();
    for (i, vendor) in every.iter().enumerate() {
        assert!(!every[..i].contains(vendor), "{vendor}");
    }
    assert_eq!(Vendor::ALL, Vendor::EVERY);
    assert_eq!(display_name("grok"), Some("Grok Build"));
}
