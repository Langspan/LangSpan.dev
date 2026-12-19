pub mod fixtures;
#[cfg(test)]
pub(crate) mod harness;
pub mod logo;
pub mod model;
pub mod motion;
pub mod shell;
pub(crate) mod slash;
#[cfg(test)]
mod tests;

pub use model::{App, Bucket, Fixture, Proof, Relation, State, Wait, Worker};
pub use motion::Palette;
pub use onboarding::Onboarding;
pub use shell::frame;

pub(crate) mod launch;
#[cfg(test)]
mod launch_tests;
pub(crate) mod live;
mod onboarding;
#[cfg(test)]
mod wiring_tests;
