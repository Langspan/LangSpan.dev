pub fn configure() -> &'static str {
    "configured"
}

#[cfg(test)]
#[path = "repo_tests.rs"]
mod tests;
