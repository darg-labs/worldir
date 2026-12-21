//! Identifiers and typed references.

use std::fmt;

/// Which layer an entity belongs to.
///
/// L0–L3 are deterministically reproducible and immutable. L4–L5 accept inference, and are the
/// only layers an agent may target — see `docs/mcp.md`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum Layer {
    /// Geometry: parts, instances, faces, edges, vertices.
    Geom = 0,
    /// Features: holes, fillets, chamfers, pockets, thickness, draft.
    Feat = 1,
    /// Interfaces: contacts, coaxial relations, fastener stacks, seats.
    Iface = 2,
    /// Assembly: joints, blocking, precedence, subassemblies, torque paths.
    Asm = 3,
    /// Semantics: standard-part identity, material, process, tolerance, cost, supplier.
    Sem = 4,
    /// Lifecycle: service intervals, spares, failure modes.
    Life = 5,
}

impl Layer {
    /// Can an agent write to this layer? Only L4 and L5.
    ///
    /// This is the structural guardrail: there is no API that writes L0–L3, so no prompt can.
    pub const fn agent_writable(self) -> bool {
        matches!(self, Layer::Sem | Layer::Life)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Layer::Geom => "L0",
            Layer::Feat => "L1",
            Layer::Iface => "L2",
            Layer::Asm => "L3",
            Layer::Sem => "L4",
            Layer::Life => "L5",
        }
    }
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Entity kind. The `(layer, kind)` pair selects a pack partition.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[repr(u8)]
pub enum Kind {
    // L0
    Document = 0,
    Part = 1,
    Instance = 2,
    Face = 3,
    Edge = 4,
    Vertex = 5,
    // L1
    Hole = 16,
    Fillet = 17,
    Chamfer = 18,
    Pocket = 19,
    Thread = 20,
    // L2
    Contact = 32,
    Coaxial = 33,
    FastenerStack = 34,
    BearingSeat = 35,
    // L3
    Joint = 48,
    Precedence = 49,
    Subassembly = 50,
    // L4
    StandardPart = 64,
    Material = 65,
    // diagnostics ride alongside entities with the same provenance discipline
    Diagnostic = 240,
}

impl Kind {
    pub const fn layer(self) -> Layer {
        match self {
            Kind::Document
            | Kind::Part
            | Kind::Instance
            | Kind::Face
            | Kind::Edge
            | Kind::Vertex => Layer::Geom,
            Kind::Hole | Kind::Fillet | Kind::Chamfer | Kind::Pocket | Kind::Thread => Layer::Feat,
            Kind::Contact | Kind::Coaxial | Kind::FastenerStack | Kind::BearingSeat => Layer::Iface,
            Kind::Joint | Kind::Precedence | Kind::Subassembly => Layer::Asm,
            Kind::StandardPart | Kind::Material => Layer::Sem,
            Kind::Diagnostic => Layer::Geom,
        }
    }
}

/// 128-bit, sortable, prefix-partitionable: `[ shard:16 | kind:8 | ordinal:104 ]`.
///
/// Shard is derived from the [`ShapeHash`] so identical parts land in the same shard globally —
/// which is what makes canonical dedup a local operation rather than a distributed join.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct EntityId(pub u128);

impl EntityId {
    pub fn new(shard: u16, kind: Kind, ordinal: u128) -> Self {
        debug_assert!(ordinal < (1u128 << 104), "ordinal overflows 104 bits");
        EntityId(((shard as u128) << 112) | ((kind as u128) << 104) | ordinal)
    }

    pub const fn shard(self) -> u16 {
        (self.0 >> 112) as u16
    }

    pub const fn kind_byte(self) -> u8 {
        ((self.0 >> 104) & 0xff) as u8
    }

    pub const fn ordinal(self) -> u128 {
        self.0 & ((1u128 << 104) - 1)
    }
}

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

/// Canonical geometric identity of a part: blake3-128 over the canonical form.
///
/// The pivot of the whole system. Collapses every copy of an `M3x8 SHCS` in the corpus to one
/// identity — see `docs/ir.md`.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
pub struct ShapeHash(pub [u8; 16]);

impl ShapeHash {
    /// Shard assignment. Top 16 bits, so identical shapes always co-locate.
    pub const fn shard(self) -> u16 {
        ((self.0[0] as u16) << 8) | self.0[1] as u16
    }
}

impl fmt::Display for ShapeHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// A typed reference into a layer.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Ref {
    pub layer: Layer,
    pub kind: Kind,
    pub id: EntityId,
}

impl Ref {
    pub fn new(kind: Kind, id: EntityId) -> Self {
        Ref {
            layer: kind.layer(),
            kind,
            id,
        }
    }
}

impl fmt::Display for Ref {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{:?}:{}", self.layer, self.kind, self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_id_roundtrips_its_fields() {
        let id = EntityId::new(0xbeef, Kind::Face, 12345);
        assert_eq!(id.shard(), 0xbeef);
        assert_eq!(id.kind_byte(), Kind::Face as u8);
        assert_eq!(id.ordinal(), 12345);
    }

    #[test]
    fn entity_ids_sort_by_shard_then_kind_then_ordinal() {
        // Sort order is what gives packs their traversal locality.
        let mut v = [
            EntityId::new(1, Kind::Face, 5),
            EntityId::new(0, Kind::Vertex, 0),
            EntityId::new(1, Kind::Face, 2),
            EntityId::new(0, Kind::Part, 9),
        ];
        v.sort();
        assert_eq!(v[0], EntityId::new(0, Kind::Part, 9));
        assert_eq!(v[1], EntityId::new(0, Kind::Vertex, 0));
        assert_eq!(v[2], EntityId::new(1, Kind::Face, 2));
        assert_eq!(v[3], EntityId::new(1, Kind::Face, 5));
    }

    #[test]
    fn only_l4_and_l5_are_agent_writable() {
        // The structural guardrail. If this test ever fails, the guardrail is gone.
        assert!(!Layer::Geom.agent_writable());
        assert!(!Layer::Feat.agent_writable());
        assert!(!Layer::Iface.agent_writable());
        assert!(!Layer::Asm.agent_writable());
        assert!(Layer::Sem.agent_writable());
        assert!(Layer::Life.agent_writable());
    }

    #[test]
    fn kind_maps_to_its_layer() {
        assert_eq!(Kind::Face.layer(), Layer::Geom);
        assert_eq!(Kind::Hole.layer(), Layer::Feat);
        assert_eq!(Kind::Coaxial.layer(), Layer::Iface);
        assert_eq!(Kind::Joint.layer(), Layer::Asm);
        assert_eq!(Kind::StandardPart.layer(), Layer::Sem);
    }
}
