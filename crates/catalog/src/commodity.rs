//! Commodity hardware the ISO tables do not describe.
//!
//! `worldir bom` on a Trident identifies 40 lines and leaves **226 to check** — and every one of
//! those 226 carries an engineer's label. Looking at what they actually are settles what the gap is:
//!
//! ```text
//!   96  M3 Heat Set                74  2020 Drop-in T-nut, M3
//!   69  2020 Drop-in T-nut, M5     61  10x11 Chain Link
//!   55  M3 Hammerhead T-Nut        27  MGN9H - Carriage
//!    9  HFSB5-2020-370-TPW-A Extrusion
//! ```
//!
//! None of those is a mystery part. They are **bought**, they are ordinary, and no ISO family
//! covers a single one of them — there is no standard for a heat-set insert or a drop-in T-nut.
//! Reporting them as "unidentified, check by hand" describes the catalogue's coverage, not the
//! part, and it buries the handful of lines that genuinely are unknown.
//!
//! # What this is, and what it is not
//!
//! This is a **lexicon**, not a catalogue. It maps a label to a *class* of bought part and nothing
//! more — no dimensions, no part number, no price. That is deliberate: the label already carries
//! what a buyer needs (`MGN9H - Carriage` and `2020 Drop-in T-nut, M3` are both searchable product
//! names), and inventing dimensions for them would be exactly the guessing a bill of materials must avoid.
//!
//! Being lexical, it fails on vocabulary it has not seen, and it fails **silently toward
//! `Unknown`** rather than toward a wrong class. A term list is weaker evidence than geometry, and
//! it is used here only for the question geometry cannot answer: *is this something you buy or
//! something you make?* Nothing about a bracket's shape says whether its maker printed it or
//! ordered it.

/// A class of bought part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Class {
    /// Threaded fastener the ISO tables missed, or a non-ISO drive.
    Fastener,
    /// Brass heat-set insert. The reason `hardware::Fit::HeatSet` exists.
    Insert,
    /// Drop-in, hammerhead or roll-in nut for extrusion slots.
    TNut,
    Bearing,
    /// Linear guide rail or its carriage.
    LinearRail,
    Belt,
    Pulley,
    /// Aluminium profile. The one class where LENGTH is part of the order.
    Extrusion,
    Magnet,
    /// Motors, fans, endstops, heaters, wiring, boards.
    Electronics,
    /// Drag chain and its links.
    DragChain,
    Spring,
    /// Bought, but none of the above.
    Other,
}

impl Class {
    pub fn label(&self) -> &'static str {
        match self {
            Class::Fastener => "fastener",
            Class::Insert => "heat-set insert",
            Class::TNut => "T-nut",
            Class::Bearing => "bearing",
            Class::LinearRail => "linear rail",
            Class::Belt => "belt",
            Class::Pulley => "pulley",
            Class::Extrusion => "extrusion",
            Class::Magnet => "magnet",
            Class::Electronics => "electronics",
            Class::DragChain => "drag chain",
            Class::Spring => "spring",
            Class::Other => "bought part",
        }
    }
}

/// Words naming a part that HOLDS something, rather than the something.
///
/// The single hardest thing about reading these labels, and it is not a spelling problem: printed
/// parts are overwhelmingly named after the bought component they carry. `side_fan_support` is
/// printed and a fan is bought. `a_stepper_lower` is printed and a stepper is bought.
/// `[a]_cable_bridge_3hole` is printed and a cable is bought. `probe_retainer_bracket` is printed
/// and a probe is bought. Matching the component noun alone puts every one of them on a purchase
/// order, which is worse than leaving them unclassified.
///
/// So a carrier word VETOES the weak terms below. It cannot veto the strong ones, because
/// `M3 Heat Set Insert Installation Tool` is a real bought item and `insert` is strong.
const CARRIER: &[&str] = &[
    "mount",
    "mounts",
    "bracket",
    "holder",
    "support",
    "cover",
    "housing",
    "adapter",
    "retainer",
    "clip",
    "carrier",
    "bridge",
    "plate",
    "block",
    "body",
    "frame",
    "skirt",
    "panel",
    "door",
    "hinge",
    "spacer block",
    "guide",
    "shroud",
    "duct",
    "riser",
    "standoff block",
    "tool",
    // POSITION IN AN ASSEMBLY. `a_stepper_lower` names where a printed part sits, not what it is,
    // and it carries no carrier noun at all — the pattern is the position word itself. A bought
    // part is described by its specification; a printed one by where it goes.
    "lower",
    "upper",
    "left",
    "right",
    "front",
    "rear",
    "top",
    "bottom",
    "inner",
    "outer",
    "mid",
    "middle",
    "side",
    "corner",
    "centre",
    "center",
];

/// Terms that name a bought part on their own, whatever else the label says.
///
/// Every one is either a multi-word product phrase or a noun that no printed part is named after.
const STRONG: &[(Class, &[&str])] = &[
    (
        Class::Insert,
        &[
            "heat set insert",
            "heatset insert",
            "threaded insert",
            "heat set",
            "heatset",
            "heat-set",
        ],
    ),
    (
        Class::TNut,
        &[
            "drop in t nut",
            "drop-in t-nut",
            "hammerhead t nut",
            "roll in t nut",
            "t nut",
            "t-nut",
            "tnut",
            "hammerhead",
        ],
    ),
    (
        Class::LinearRail,
        &[
            "linear rail",
            "linear guide",
            "mgn7",
            "mgn9",
            "mgn12",
            "mgn15",
            "mgn9h",
            "mgn12h",
        ],
    ),
    (
        Class::DragChain,
        &["chain link", "drag chain", "cable chain", "energy chain"],
    ),
    (Class::Extrusion, &["extrusion", "hfsb5", "v-slot", "vslot"]),
    (Class::Belt, &["gt2 belt", "timing belt"]),
    (Class::Magnet, &["magnet"]),
    (Class::Spring, &["spring"]),
    (Class::Bearing, &["bearing", "bushing"]),
    (
        Class::Fastener,
        &[
            "self tapping screw",
            "self-tapping",
            "set screw",
            "grub screw",
            "shcs",
            "bhcs",
            "fhcs",
            "screw",
            "bolt",
            "washer",
            "hex nut",
            "lock nut",
            "locknut",
            "nut",
            "rivet",
            "dowel",
            "sts",
            "leadscrew",
            "lead screw",
            "threaded rod",
        ],
    ),
];

/// Vocabulary added after reading the corpus's own CHECK list rather than guessing in advance.
///
/// Every term here was a line somebody would otherwise have resolved by hand: `M3 Locknut`,
/// `M2x10 STS`, `Rubber Foot`, `PTFE (36mm)`, `221-415` (a WAGO lever connector). Extending a
/// lexicon from what the data actually contains is the only way it gets to be right; extending it
/// from imagination is how it acquires terms that fire on printed parts.
const OBSERVED: &[(Class, &[&str])] = &[
    (Class::DragChain, &["fixed end", "moving end"]),
    (
        Class::Electronics,
        &[
            "wago", "221 415", "221 413", "ferrule", "contacts", "terminal",
        ],
    ),
    // Components ON a board, not parts of a machine. A Voron 0.2 STEP carries a full PCB model:
    // 256 QFN40 packages, 72 R0603 resistors, 22 2.54mm headers. Nobody orders those to build a
    // printer — the BOARD is the line item — but they must be classified rather than left in a
    // "check by hand" list 256 deep. Package codes are EIA/JEDEC and vendor-independent.
    (
        Class::Electronics,
        &[
            "r0402",
            "r0603",
            "r0805",
            "r1206",
            "c0402",
            "c0603",
            "c0805",
            "c1206",
            "qfn",
            "qfn40",
            "qfp",
            "tqfp",
            "lqfp",
            "soic",
            "sot",
            "sot23",
            "bga",
            "dfn",
            "sod",
            "hdr",
            "led0603",
            "led0805",
            "pinhdr",
            "kf301",
            "jst",
            "molex",
            "smd",
            "resistor",
            "capacitor",
            "diode",
            "transistor",
            "inductor",
            "crystal",
            "oscillator",
            "header",
        ],
    ),
    (
        Class::Other,
        &[
            "rubber foot",
            "foot",
            "ptfe",
            "vhb",
            "foam tape",
            "tape",
            "grommet",
            "zip tie",
            "cable tie",
            "din rail",
            "din3 rail",
            "din clip",
            "desiccant",
            "thermal pad",
        ],
    ),
];

/// Terms that name a bought part ONLY when the label does not also name a carrier.
///
/// `stepper` is a bought motor; `a_stepper_lower` is the printed part it bolts to.
const WEAK: &[(Class, &[&str])] = &[
    (Class::LinearRail, &["carriage"]),
    (
        Class::Pulley,
        &["idler pulley", "toothed idler", "pulley", "idler"],
    ),
    (Class::Belt, &["belt"]),
    (
        Class::Electronics,
        &[
            "stepper motor",
            "stepper",
            "motor",
            "fan",
            "endstop",
            "thermistor",
            "heater",
            "hotend",
            "psu",
            "power supply",
            "raspberry",
            "mcu",
            "board",
            "wire",
            "cable",
            "connector",
            "switch",
            "led",
            "display",
            "probe",
            "solenoid",
            "relay",
        ],
    ),
];

/// Classify a label as a bought part, or `None` if nothing matches.
///
/// Returns the class and the term that matched, so a caller can show *why* — a classification
/// nobody can inspect is one nobody can correct.
pub fn classify(label: &str) -> Option<(Class, &'static str)> {
    let hay = normalise(label);
    for (class, terms) in STRONG.iter().chain(OBSERVED) {
        for t in *terms {
            if contains_word(&hay, t) {
                return Some((*class, t));
            }
        }
    }
    // A carrier word means the label names the thing that HOLDS the component, not the component.
    if CARRIER.iter().any(|c| contains_word(&hay, c)) {
        return None;
    }
    for (class, terms) in WEAK {
        for t in *terms {
            if contains_word(&hay, t) {
                return Some((*class, t));
            }
        }
    }
    None
}

/// Lowercase, and every run of non-alphanumerics to a single space.
///
/// `2020 Drop-in T-nut, M3` and `M3 Drop In T Nut` must reach the same term.
fn normalise(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push(' ');
    let mut space = true;
    let mut alpha_run = 0usize;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            // Split at a letter→digit boundary, but only when the letters form a WORD.
            //
            // Sovol writes `base linear bearing2`, and without the split the trailing digit fuses
            // into the noun so `bearing` never matches. Splitting unconditionally is worse: it
            // turns the package code `R0603` into `r 0603` and loses 72 parts the other way. Three
            // letters is the shortest thing that is a word rather than a designator.
            if alpha_run >= 3 && c.is_ascii_digit() && !space {
                out.push(' ');
                alpha_run = 0;
            }
            out.extend(c.to_lowercase());
            alpha_run = if c.is_ascii_alphabetic() {
                alpha_run + 1
            } else {
                0
            };
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
            alpha_run = 0;
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

/// Whole-word containment. Both sides are already space-padded by `normalise`.
///
/// Substring matching alone classed `screwdriver holder` as a screw and, worse, matched `nut`
/// inside `nutplate mount` — a printed part.
fn contains_word(hay: &str, needle: &str) -> bool {
    // Plurals too. `Needle_Bearings` failed against `bearing` for want of one letter, which is a
    // silly way to send a part to manual review.
    hay.contains(&format!(" {needle} ")) || hay.contains(&format!(" {needle}s "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_labels_that_actually_appear_in_the_corpus_classify() {
        // Taken verbatim from the Trident BOM's unidentified lines, in descending instance count.
        for (label, want) in [
            ("M3 Heat Set", Class::Insert),
            ("2020 Drop-in T-nut, M3", Class::TNut),
            ("M3 Hammerhead T-Nut", Class::TNut),
            ("10x11 Chain Link", Class::DragChain),
            ("MGN9H - Carriage", Class::LinearRail),
            ("M2x10 Self Tapping Screw", Class::Fastener),
            ("M3 Roll-In T Nut", Class::TNut),
            ("HFSB5-2020-370-TPW-A Extrusion", Class::Extrusion),
            ("M5 Heat set", Class::Insert),
        ] {
            let got = classify(label);
            assert_eq!(got.map(|c| c.0), Some(want), "{label} -> {got:?}");
        }
    }

    #[test]
    fn the_specific_class_wins_over_the_general_one() {
        // Every one of these contains a general term too. A drop-in T-nut contains "nut", and
        // classing it as a fastener would put it in the wrong section of a shopping list.
        assert_eq!(classify("2020 Drop-in T-nut, M3").unwrap().0, Class::TNut);
        assert_eq!(classify("M3 Heat Set Insert").unwrap().0, Class::Insert);
        assert_eq!(classify("GT2 Belt").unwrap().0, Class::Belt);
    }

    #[test]
    fn a_printed_part_named_after_what_it_holds_is_not_bought() {
        // The failure that matters, and the reason CARRIER exists. Every one of these is a printed
        // Voron part named after a bought component: a fan support is not a fan, a stepper lower is
        // not a stepper, a cable bridge is not a cable. Matching the component noun put all of them
        // on a purchase order.
        for label in [
            "z_rear_insert_2hole",
            "side_skirt_a_350_x2",
            "[a]_cable_bridge_3hole",
            "x_carriage_frame_left",
            "idler_housing_x2",
            "skirt_corner_a_x2",
            "a_stepper_lower",
            "side_fan_support_x2",
            "probe_retainer_bracket",
            "lrs_psu_bracket_x2",
            "z_drive_bottom_mount",
        ] {
            assert_eq!(classify(label), None, "{label} was classed as bought");
        }
    }

    #[test]
    fn a_carrier_word_cannot_veto_a_strong_term() {
        // The other direction: `M3 Heat Set Insert Installation Tool` contains a carrier word and
        // is still bought. Strong terms name a part no printed component is named after.
        assert_eq!(
            classify("M3 Heat Set Insert Installation Tool").unwrap().0,
            Class::Insert
        );
        assert_eq!(
            classify("M5x10 SHCS mounting bolt").unwrap().0,
            Class::Fastener
        );
    }

    #[test]
    fn a_designator_survives_tokenisation_but_a_word_still_splits() {
        // Both directions of the same rule. `bearing2` must find `bearing`; `R0603` must not
        // become `r 0603`. Three letters separates a word from a package code.
        assert_eq!(classify("base linear bearing2").unwrap().0, Class::Bearing);
        assert_eq!(classify("R0603").unwrap().0, Class::Electronics);
        assert_eq!(
            classify("platform board 2").map(|c| c.0),
            Some(Class::Electronics)
        );
    }

    #[test]
    fn a_term_only_matches_on_whole_words() {
        // `nut` inside `nutplate` and `screw` inside `screwdriver` both fired before this.
        assert_eq!(classify("nutplate mount"), None);
        assert_eq!(classify("screwdriver holder"), None);
        // And the whole word still matches at either end of the label.
        assert!(classify("nut").is_some());
        assert!(classify("M5 washer").is_some());
    }

    #[test]
    fn an_unrecognised_label_abstains_rather_than_guessing() {
        assert_eq!(classify("(Unsaved)"), None);
        assert_eq!(classify("PRODUCT_NAME"), None);
        assert_eq!(classify(""), None);
    }
}
