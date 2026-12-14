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

#[cfg(all())]
mod drawer;
#[cfg(all())]
mod map;

pub use model::{App, Bucket, Fixture, LAYOUTS, Proof, Relation, STAGES, State, Wait, Worker};
pub use motion::{Motion, Palette};
pub use view::render;

#[cfg(test)]
mod new_swarm;
#[cfg(test)]
mod onboarding;
