pub mod fixtures;
#[cfg(test)]
pub(crate) mod harness;
pub mod model;
pub mod motion;
#[cfg(test)]
mod tests;
pub mod view;

pub use model::{App, Bucket, Fixture, LAYOUTS, Proof, Relation, STAGES, State, Wait, Worker};
pub use motion::{Motion, Palette};
pub use view::render;

pub mod new_swarm;
pub mod onboarding;
