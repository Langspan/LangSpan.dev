pub mod report;
#[cfg(test)] mod fake { pub fn later() { todo!() } }
pub mod help;
pub mod skills;
pub mod slash;
#[path = "setup/repository.rs"]
mod repository;
#[cfg(test)]
mod fixtures {
    mod sample;
}
