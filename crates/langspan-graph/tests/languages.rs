//! What the crate reads from source text in each language, one program: a test
//! file is a module here.

#[path = "languages/calls.rs"]
mod calls;
#[path = "languages/extract.rs"]
mod extract;
#[path = "languages/renames.rs"]
mod renames;
#[path = "languages/resolve.rs"]
mod resolve;
