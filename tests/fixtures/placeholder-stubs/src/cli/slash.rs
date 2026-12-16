pub fn run(command: &str) -> Result<(), String> {
    match command {
        "/swarm" => Ok(()),
        _ => Err(format!("{command} is not implemented")),
    }
}
