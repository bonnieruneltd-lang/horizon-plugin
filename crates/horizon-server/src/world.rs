//! World layer (block registry, 16³ palette sections, chunk load/unload, block
//! entities).
//!
//! **Empty placeholder in I0** (ADR-0001 §1): declared so the module layout is
//! fixed, with no behaviour. I2 fills it. Nothing in `horizon-server` may hold
//! world state outside a region task.
