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
fn each_id_appears_once_across_the_derived_tables() {
    let ids: Vec<_> = HOST_TABLE.iter().map(|row| row.id).collect();
    for id in &ids {
        assert_eq!(ids.iter().filter(|other| *other == id).count(), 1, "{id}");
        assert!(display_name(id).is_some(), "{id}");
    }
    for vendor in Vendor::ALL {
        assert_eq!(
            ids.iter().filter(|id| **id == vendor.name()).count(),
            1,
            "{vendor:?}"
        );
        assert_eq!(Vendor::from_name(vendor.name()), Some(vendor));
        assert_eq!(display_name(vendor.name()), Some(vendor.display_name()));
    }
    let every: Vec<_> = Vendor::ALL.iter().map(|v| v.name()).collect();
    for (i, vendor) in every.iter().enumerate() {
        assert!(!every[..i].contains(vendor), "{vendor}");
    }
    assert_eq!(display_name("grok"), Some("Grok Build"));
}
