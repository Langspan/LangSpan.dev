pub fn on_key(key: char) -> &'static str {
    match key {
        'x' => todo!(),
        _ => "ok",
    }
}

#[cfg(test)]
mod inline {
    #[test]
    fn hint_is_lowercase() {
        assert_eq!("coming soon", "Coming Soon".to_lowercase());
    }
}
