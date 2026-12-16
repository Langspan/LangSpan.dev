pub const BODY: &str = include_str!("skills/land.md");

pub fn show(verbose: bool) {
    if verbose {
        println!("{BODY}");
    }
}
