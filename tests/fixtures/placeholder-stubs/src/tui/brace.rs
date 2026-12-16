#[cfg(test)]
mod tests {
    #[test]
    fn opens_a_brace() {
        let _ = "{";
        let _ = '{';
    }
}

pub fn after<'a>(name: &'a str) -> &'a str {
    todo!("{name}")
}
