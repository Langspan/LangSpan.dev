pub mod fixtures;
#[cfg(test)]
pub(crate) mod harness;
mod header;
pub mod model;
pub mod motion;
mod progress;
pub mod shell;
#[cfg(test)]
mod tests;
pub mod view;

#[cfg(test)]
mod drawer;
#[cfg(test)]
mod map;

pub use model::{App, Bucket, Fixture, LAYOUTS, Proof, Relation, STAGES, State, Wait, Worker};
pub use motion::{Motion, Palette};
pub use view::render;

mod launch;
#[cfg(test)]
mod new_swarm;
mod onboarding;
pub(crate) use launch::open;
