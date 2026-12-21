//! Robot assembly operations, derived from L2.
//!
//! A fastener stack is already an operation: bolt, clamped members, world axis, grip. This module
//! states it as one: **drive this screw, along this direction, this far**, with the members it
//! clamps placed first. That last clause is the only ordering claimed, and it is the small L3 this
//! compiler can justify: you cannot fit a bolt before the things it clamps are in place. A full
//! assembly sequence is not derivable from parts alone and is not claimed.

use crate::compile::Compiled;
use eir::{Determined, EntityId, FastenerStack, Kind, Ref, StackEnd};
use passes::interfaces::{xform_dir, xform_point, PartRole};

/// How the screw is driven, where the geometry lets that be determined.
#[derive(Debug, Clone)]
pub struct Drive {
    /// Unit vector from the head towards the tip, world frame.
    pub direction: [f64; 3],
    /// World point where the head seats (under-head face on the axis).
    pub seat: [f64; 3],
    /// World point of the tip when seated.
    pub tip: [f64; 3],
}

/// One screw-driving operation.
#[derive(Debug, Clone)]
pub struct ScrewOp {
    pub stack: EntityId,
    pub bolt_instance: EntityId,
    pub bolt_part: EntityId,
    pub bolt_id: Option<String>,
    pub tool: Option<String>,
    /// A point on the axis and its unsigned direction, world frame.
    pub axis: [f64; 6],
    /// `None` when head and shank could not both be found on the bolt: the axis is then known but
    /// which way along it the screw advances is not, and that is reported rather than guessed.
    pub drive: Option<Drive>,
    /// How far the screw travels from first engagement to seated: its length under the head.
    pub depth_mm: Option<f64>,
    pub depth_basis: &'static str,
    pub grip_mm: f64,
    pub engagement_mm: Determined<f64>,
    pub clamped: Vec<EntityId>,
    pub washers: Vec<EntityId>,
    pub end: StackEnd,
    /// Instances that must be placed before this screw is driven.
    pub after: Vec<EntityId>,
}

/// One placement operation: an instance that is not a screw in a resolved stack.
#[derive(Debug, Clone)]
pub struct PlaceOp {
    pub instance: EntityId,
    pub part: EntityId,
    pub identity: Option<String>,
    pub label: Option<String>,
    /// Instance origin, world frame, mm.
    pub position: [f64; 3],
    /// Screw operations that need this instance in place first.
    pub before: Vec<EntityId>,
}

pub struct Ops {
    pub screws: Vec<ScrewOp>,
    pub places: Vec<PlaceOp>,
}

fn unit(v: [f64; 3]) -> Option<[f64; 3]> {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (n > 1e-12 && n.is_finite()).then(|| [v[0] / n, v[1] / n, v[2] / n])
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Head and shank of the bolt, measured on the bolt's own shafts placed in the world.
fn drive_of(c: &Compiled, s: &FastenerStack, thread: Option<f64>) -> Option<Drive> {
    let inst = c.instances.get(&s.bolt.id)?;
    let shafts = c.shafts.get(&inst.part.id)?;
    let u = unit([s.axis[3], s.axis[4], s.axis[5]])?;
    let p0 = [s.axis[0], s.axis[1], s.axis[2]];
    // Each shaft as (diameter, lo, hi) along u, keeping only those on the stack's axis.
    let mut on_axis: Vec<(f64, f64, f64)> = Vec::new();
    for h in shafts {
        let pos = xform_point(&inst.transform, [h.axis[0], h.axis[1], h.axis[2]]);
        let dir = xform_dir(&inst.transform, [h.axis[3], h.axis[4], h.axis[5]]);
        if dot(dir, u).abs() < 0.999 {
            continue;
        }
        let v = [pos[0] - p0[0], pos[1] - p0[1], pos[2] - p0[2]];
        let along = dot(v, u);
        let perp2 = dot(v, v) - along * along;
        if perp2 > 0.05 * 0.05 {
            continue;
        }
        let s0 = along;
        let s1 = if dot(dir, u) >= 0.0 {
            s0 + h.depth
        } else {
            s0 - h.depth
        };
        if h.depth <= 0.0 {
            continue;
        }
        on_axis.push((h.diameter, s0.min(s1), s0.max(s1)));
    }
    // Shank: at the thread diameter where it is known, else the narrowest. Head: the widest.
    let shank = match thread {
        Some(t) => on_axis
            .iter()
            .filter(|x| (x.0 - t).abs() <= 0.5)
            .min_by(|a, b| (a.0 - t).abs().total_cmp(&(b.0 - t).abs())),
        None => on_axis.iter().min_by(|a, b| a.0.total_cmp(&b.0)),
    }?;
    let head = on_axis.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
    if head.0 <= shank.0 + 0.2 {
        return None;
    }
    let (head_mid, shank_mid) = ((head.1 + head.2) / 2.0, (shank.1 + shank.2) / 2.0);
    if (head_mid - shank_mid).abs() < 1e-6 {
        return None;
    }
    // The screw advances from its head towards its tip.
    let sign = if shank_mid < head_mid { -1.0 } else { 1.0 };
    let dir = [u[0] * sign, u[1] * sign, u[2] * sign];
    let (seat_s, tip_s) = if sign < 0.0 {
        (head.1, shank.1)
    } else {
        (head.2, shank.2)
    };
    let at = |t: f64| [p0[0] + u[0] * t, p0[1] + u[1] * t, p0[2] + u[2] * t];
    Some(Drive {
        direction: dir,
        seat: at(seat_s),
        tip: at(tip_s),
    })
}

pub fn derive(c: &Compiled) -> Ops {
    let mut screws = Vec::new();
    let mut bolts: std::collections::BTreeSet<EntityId> = Default::default();
    for s in &c.l2.stacks {
        let Some(inst) = c.instances.get(&s.bolt.id) else {
            continue;
        };
        bolts.insert(inst.id);
        let ident = c.identity.get(&inst.part.id);
        let thread = ident.and_then(|i| i.thread_mm);
        let drive = drive_of(c, s, thread);
        let (depth_mm, depth_basis) = match ident.and_then(|i| i.length_mm) {
            Some(l) => (Some(l), "catalogue length under the head"),
            None => match &drive {
                Some(d) => {
                    let v = [
                        d.tip[0] - d.seat[0],
                        d.tip[1] - d.seat[1],
                        d.tip[2] - d.seat[2],
                    ];
                    (Some(dot(v, v).sqrt()), "measured shank span")
                }
                None => (None, "not determined: bolt unidentified and head not found"),
            },
        };
        let mut after: Vec<EntityId> = s
            .clamped
            .iter()
            .chain(s.washers.iter())
            .map(|r| r.id)
            .collect();
        match &s.end {
            StackEnd::Nut(r) => after.push(r.id),
            StackEnd::TappedHole { part, .. } => after.push(part.id),
            StackEnd::Unterminated => {}
        }
        after.sort();
        after.dedup();
        screws.push(ScrewOp {
            stack: s.id,
            bolt_instance: inst.id,
            bolt_part: inst.part.id,
            bolt_id: s.bolt_id.clone(),
            tool: s.bolt_id.as_deref().and_then(robot::driver_for),
            axis: s.axis,
            drive,
            depth_mm,
            depth_basis,
            grip_mm: s.grip_length,
            engagement_mm: s.engagement,
            clamped: s.clamped.iter().map(|r| r.id).collect(),
            washers: s.washers.iter().map(|r| r.id).collect(),
            end: s.end.clone(),
            after,
        });
    }

    let mut places = Vec::new();
    for (id, inst) in &c.instances {
        if bolts.contains(id) {
            continue;
        }
        let before: Vec<EntityId> = screws
            .iter()
            .filter(|op| op.after.contains(id))
            .map(|op| op.stack)
            .collect();
        places.push(PlaceOp {
            instance: *id,
            part: inst.part.id,
            identity: c.identity.get(&inst.part.id).map(|i| i.id.clone()),
            label: inst
                .name
                .as_deref()
                .map(eir::label::strip_occurrence_suffix),
            position: [inst.transform[3], inst.transform[7], inst.transform[11]],
            before,
        });
    }
    Ops { screws, places }
}

/// Is this instance a bolt in some resolved stack?
pub fn is_bolt(c: &Compiled, r: &Ref) -> bool {
    r.kind == Kind::Instance && c.l2.stacks.iter().any(|s| s.bolt.id == r.id)
}

pub fn role_name(r: PartRole) -> &'static str {
    match r {
        PartRole::Bolt => "bolt",
        PartRole::Nut => "nut",
        PartRole::Washer => "washer",
        PartRole::Bearing => "bearing",
        PartRole::Member => "member",
    }
}
