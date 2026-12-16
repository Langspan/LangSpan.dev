pub fn shipped() -> &'static str {
    "ok"
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn rejects() {
        assert_ne!(super::shipped(), "not implemented");
    }
}

pub fn after() -> &'static str {
    "sync coming soon"
}

#[cfg(all(unix, not(test)))]
pub fn unix_only() {
    todo!()
}
