//! A subtractive synthesizer built from first principles.
//!
//! Start with [`signal`], the idea everything else rests on, then [`osc`].

pub mod env;
pub mod event;
pub mod filter;
pub mod lfo;
pub mod live;
pub mod noise;
pub mod osc;
pub mod plot;
pub mod render;
pub mod signal;
