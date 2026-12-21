//! Label normalisation.
//!
//! A [`crate::RawLabel`] is what a human typed into a CAD tree, so it arrives carrying the
//! exporter's bookkeeping: `M3x8 SHCS (107)`, `Corner Clip 6mm_12`, `F695 ZZ(Mirror)`. Those
//! suffixes name an *occurrence*, not a part, and treating them as part of the name turns one
//! fastener into 118 different ones.
//!
//! This lives in `eir` rather than in whichever crate needed it first because more than one
//! consumer must agree on it. The catalogue harvester and the object-plane compactor both decide
//! whether two labels are "the same name"; if they normalise differently, they disagree about the
//! parts graph while both believing they are right. The IR defines what a label is, so it defines
//! what normalising one means.
//!
//! Normalisation is deliberately **syntactic only**. `M3 Threaded Insert` ≡ `M3 Heat Set` is a
//! genuine synonym that no string rule can discover — that requires geometric evidence, and it is
//! handled elsewhere on purpose. Baking domain synonyms in here would be guessing with the
//! authority of a deterministic pass.

/// Strip exporter occurrence bookkeeping from a label.
///
/// Handles the three conventions observed across the corpus, applied repeatedly because they nest
/// (`M3x8 SHCS (110) (1)`):
///
/// * ` (12)` — trailing parenthesised index;
/// * `_12` — trailing underscore index;
/// * `(Mirror)` — a mirrored occurrence, which names the same part.
///
/// A parenthesised group that is not purely digits is left alone: `2020 Drop-in T-nut, M3` must not
/// lose anything, and `92095A179_NO THREADS_...` must keep its McMaster number.
pub fn strip_occurrence_suffix(s: &str) -> String {
    let mut out = s.trim();
    loop {
        let t = out.trim_end();
        // `(Mirror)` — no space required before it, and the exporter emits it both ways.
        if let Some(stripped) = t
            .strip_suffix("(Mirror)")
            .or_else(|| t.strip_suffix(" (Mirror)"))
        {
            if !stripped.trim().is_empty() {
                out = stripped;
                continue;
            }
        }
        // Trailing `_1`, `_2`.
        if let Some(us) = t.rfind('_') {
            let tail = &t[us + 1..];
            if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) && us > 0 {
                out = &t[..us];
                continue;
            }
        }
        if !t.ends_with(')') {
            return t.to_owned();
        }
        let Some(open) = t.rfind(" (") else {
            return t.to_owned();
        };
        if t[open + 2..t.len() - 1].chars().all(|c| c.is_ascii_digit()) && open + 2 < t.len() - 1 {
            out = &t[..open];
        } else {
            return t.to_owned();
        }
    }
}

/// Fold case, separators and whitespace.
///
/// `M3_Washer` and `M3 Washer` differ by a keystroke convention, not by meaning, and measured on
/// the corpus that accident alone accounted for three "wrong" identifications.
pub fn normalise(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for c in s.chars() {
        let c = if c == '_' || c == '-' { ' ' } else { c };
        if c.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.extend(c.to_lowercase());
            prev_space = false;
        }
    }
    out.trim_end().to_owned()
}

/// Both, in the order that matters: strip bookkeeping, then fold.
///
/// Folding first would turn `_12` into ` 12`, and the suffix stripper would no longer recognise it.
pub fn canonical(s: &str) -> String {
    normalise(&strip_occurrence_suffix(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occurrence_indices_do_not_make_new_parts() {
        for s in [
            "M3x8 SHCS (107)",
            "M3x8 SHCS (110) (1)",
            "M3x8 SHCS_2",
            "M3x8 SHCS",
        ] {
            assert_eq!(strip_occurrence_suffix(s), "M3x8 SHCS", "failed on {s}");
        }
    }

    #[test]
    fn mirrored_occurrences_name_the_same_part() {
        assert_eq!(strip_occurrence_suffix("F695 ZZ(Mirror)"), "F695 ZZ");
        assert_eq!(
            strip_occurrence_suffix("M5 1mm Spacer(Mirror)"),
            "M5 1mm Spacer"
        );
        assert_eq!(
            strip_occurrence_suffix("MGN9H - Carriage (2)(Mirror)"),
            "MGN9H - Carriage"
        );
    }

    #[test]
    fn meaningful_parentheses_and_numbers_survive() {
        // Stripping too eagerly silently merges real parts, which is worse than not stripping.
        assert_eq!(
            strip_occurrence_suffix("2020 Drop-in T-nut, M3"),
            "2020 Drop-in T-nut, M3"
        );
        assert_eq!(strip_occurrence_suffix("Bracket (left)"), "Bracket (left)");
        assert_eq!(
            strip_occurrence_suffix("92095A179_NO THREADS_Button Head Hex Drive Screw"),
            "92095A179_NO THREADS_Button Head Hex Drive Screw"
        );
        // A label that is *only* an index keeps it — there would be nothing left otherwise.
        assert_eq!(strip_occurrence_suffix("(1)"), "(1)");
    }

    #[test]
    fn separators_and_case_fold_together() {
        assert_eq!(normalise("M3_Washer"), "m3 washer");
        assert_eq!(normalise("M3 Washer"), "m3 washer");
        assert_eq!(normalise("corner_clip_6mm"), "corner clip 6mm");
        assert_eq!(normalise("Corner Clip 6mm"), "corner clip 6mm");
    }

    #[test]
    fn canonical_strips_before_folding() {
        // Order matters: folding first turns `_12` into ` 12`, which the stripper cannot see.
        assert_eq!(canonical("Corner Clip 6mm_12"), "corner clip 6mm");
        assert_eq!(canonical("corner_clip_6mm (7)"), "corner clip 6mm");
        assert_eq!(
            canonical("Corner Clip 6mm_12"),
            canonical("corner_clip_6mm (7)")
        );
    }

    #[test]
    fn genuine_synonyms_are_left_for_geometry_to_decide() {
        // No string rule can know these are the same part, and pretending otherwise would put a
        // guess behind a deterministic pass.
        assert_ne!(canonical("M3 Threaded Insert"), canonical("M3 Heat Set"));
        assert_ne!(canonical("M5 1mm Shim"), canonical("M5 1mm Spacer"));
    }
}
