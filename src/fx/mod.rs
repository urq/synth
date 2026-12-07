//! # Effects: processing the finished sound
//!
//! Everything up to now builds a voice. Effects come after: they take the
//! mixed output of every voice and transform it, the way pedals or a
//! mixing desk's effects work on a whole instrument. Each effect is plain
//! sample-in, sample-out processing, so it works on live play and renders
//! alike.

pub mod gate;
pub mod stutter;
pub mod tape;
