//! ISO 10303-21 (STEP Part 21) reader.
//!
//! # Why a generic entity table rather than generated bindings
//!
//! `ruststep` ships pre-generated bindings for AP201 and AP203 only, and the corpus is
//! dominated by **AP214** (`AUTOMOTIVE_DESIGN` — what Voron 2.4 uses) with AP242 growing. The
//! planned route was to generate AP214/AP242 bindings with `espr`.
//!
//! We take a different route, for a reason that is specific to this workload: **L0 needs about
//! fifteen entity types out of roughly a thousand.** `PRODUCT`, `PRODUCT_DEFINITION`,
//! `NEXT_ASSEMBLY_USAGE_OCCURRENCE`, `ADVANCED_FACE`, the five analytic surfaces,
//! `AXIS2_PLACEMENT_3D`, `CARTESIAN_POINT`, `DIRECTION`, `MANIFOLD_SOLID_BREP`,
//! `CLOSED_SHELL`, `FACE_BOUND`. Part 21's *syntax* is schema-independent; only the entity
//! *semantics* differ between APs, and the entities we need are shared across AP203, AP214 and
//! AP242 with the same names and argument orders.
//!
//! So: parse the syntax generically into a typed entity table, then layer thin typed views over
//! the handful of entities that matter. This removes AP214 generation from the critical path,
//! works on AP203/AP214/AP242/unknown schemas alike, and is dramatically less code than a
//! thousand generated structs of which we would use fifteen.
//!
//! Full `espr` generation stays available for later phases that need PMI/GD&T (AP242), where
//! the entity surface is genuinely wide.

pub mod entity;
pub mod parser;
pub mod views;

pub use entity::{Entity, EntityTable, Value};
pub use parser::{parse, parse_header, Header, ParseStats};
pub use views::*;

pub mod chars;
