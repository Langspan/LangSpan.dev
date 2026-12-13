use langspan::install::{HOST_TABLE, Hooks, Vendor, display_name};

#[test]
fn every_vendor_includes_hermes() {
    assert!(Vendor::EVERY.contains(&Vendor::Hermes));
    assert_eq!(Vendor::from_name("hermes"), Some(Vendor::Hermes));
    assert_eq!(Vendor::Hermes.display_name(), "Hermes");
    assert_eq!(Vendor::Hermes.hooks(), Hooks::PerProfile);
    assert!(!Vendor::ALL.contains(&Vendor::Hermes));
}

#[test]
fn each_id_names_its_own_vendor() {
    let pairs = [
        ("claude-code", Vendor::ClaudeCode),
        ("codex", Vendor::Codex),
        ("cursor", Vendor::Cursor),
        ("antigravity", Vendor::Antigravity),
        ("hermes", Vendor::Hermes),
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
    let all: Vec<_> = Vendor::EVERY
        .into_iter()
        .filter(|vendor| vendor.hooks() != Hooks::PerProfile)
        .collect();
    assert_eq!(Vendor::ALL.to_vec(), all);
    assert_eq!(display_name("grok"), Some("Grok Build"));
}
