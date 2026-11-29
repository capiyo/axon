#[rustfmt::skip]
pub mod mongo_entities;

include!("base.rs");
include!("impl.rs");

#[cfg(test)]
include!("tests.rs");
