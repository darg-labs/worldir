//! Byte-level Part 21 parser.
//!
//! Parses by grammar, not by line. Records routinely span many lines and `;` occurs inside
//! string literals, so line-splitting or `;`-splitting both corrupt real files.

use crate::entity::{Entity, EntityTable, Value};
use anyhow::{bail, Result};

/// The FILE_* metadata from the HEADER section.
#[derive(Debug, Default, Clone)]
pub struct Header {
    pub name: String,
    pub time_stamp: String,
    pub originating_system: String,
    pub preprocessor_version: String,
    /// Raw `FILE_SCHEMA` strings, e.g. `AUTOMOTIVE_DESIGN { 1 0 10303 214 3 1 1 }`.
    pub schemas: Vec<String>,
}

impl Header {
    /// Which application protocol this file declares.
    pub fn ap(&self) -> eir::SourceSchema {
        for s in &self.schemas {
            let u = s.to_ascii_uppercase();
            // Match on the ISO 10303 part number in the schema identifier, which is the
            // authoritative signal; the leading name is a convention that exporters vary.
            if u.contains("10303 242") || u.contains("AP242") {
                return eir::SourceSchema::Ap242;
            }
            if u.contains("10303 214") || u.contains("AUTOMOTIVE_DESIGN") || u.contains("AP214") {
                return eir::SourceSchema::Ap214;
            }
            if u.contains("10303 203") || u.contains("CONFIG_CONTROL_DESIGN") || u.contains("AP203")
            {
                return eir::SourceSchema::Ap203;
            }
        }
        eir::SourceSchema::StepUnknown
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ParseStats {
    pub bytes: usize,
    pub entities: usize,
    pub complex_entities: usize,
    /// Records that failed to parse and were skipped. A non-zero count sets `Document.partial`.
    pub skipped: usize,
}

struct Lexer<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Lexer<'a> {
    fn new(b: &'a [u8]) -> Self {
        Lexer { b, i: 0 }
    }

    #[inline]
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    /// Skip whitespace and `/* ... */` comments. Comments may appear between any two tokens.
    fn skip_trivia(&mut self) {
        loop {
            while let Some(c) = self.peek() {
                if c.is_ascii_whitespace() {
                    self.i += 1;
                } else {
                    break;
                }
            }
            if self.b[self.i..].starts_with(b"/*") {
                match memchr::memmem::find(&self.b[self.i + 2..], b"*/") {
                    Some(off) => self.i += 2 + off + 2,
                    // Unterminated comment: consume the rest rather than loop forever.
                    None => self.i = self.b.len(),
                }
            } else {
                return;
            }
        }
    }

    /// Read a `'...'` literal, unescaping the doubled-quote form.
    fn read_string(&mut self) -> Result<Box<str>> {
        debug_assert_eq!(self.peek(), Some(b'\''));
        self.i += 1;
        let start = self.i;
        let mut owned: Option<String> = None;
        loop {
            match memchr::memchr(b'\'', &self.b[self.i..]) {
                None => bail!("unterminated string literal at byte {start}"),
                Some(off) => {
                    let q = self.i + off;
                    if self.b.get(q + 1) == Some(&b'\'') {
                        // Escaped quote: accumulate and continue past both.
                        let buf = owned.get_or_insert_with(String::new);
                        buf.push_str(&String::from_utf8_lossy(&self.b[start.max(self.i)..q]));
                        buf.push('\'');
                        self.i = q + 2;
                    } else {
                        let tail = String::from_utf8_lossy(&self.b[start.max(self.i)..q]);
                        let out = match owned {
                            Some(mut buf) => {
                                buf.push_str(&tail);
                                buf
                            }
                            None => tail.into_owned(),
                        };
                        self.i = q + 1;
                        // Part-21 character escapes, decoded here so no consumer ever sees them.
                        // `\X\D2\X\FD` is one Chinese character, and 256 parts in one corpus
                        // assembly carried nothing else in their names.
                        return Ok(match crate::chars::decode(&out) {
                            std::borrow::Cow::Borrowed(_) => out.into_boxed_str(),
                            std::borrow::Cow::Owned(d) => d.into_boxed_str(),
                        });
                    }
                }
            }
        }
    }

    fn read_number(&mut self) -> Result<Value> {
        let start = self.i;
        if matches!(self.peek(), Some(b'+') | Some(b'-')) {
            self.i += 1;
        }
        let mut is_real = false;
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => self.i += 1,
                b'.' => {
                    is_real = true;
                    self.i += 1;
                }
                b'e' | b'E' => {
                    is_real = true;
                    self.i += 1;
                    if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        let s = std::str::from_utf8(&self.b[start..self.i])?;
        if is_real {
            // Part 21 writes `1.` and `-2.5E-3`; Rust's parser accepts both.
            Ok(Value::Real(s.parse::<f64>()?))
        } else {
            Ok(Value::Int(s.parse::<i64>()?))
        }
    }

    fn read_ident(&mut self) -> &'a [u8] {
        let start = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == b'_' || c == b'-' {
                self.i += 1;
            } else {
                break;
            }
        }
        &self.b[start..self.i]
    }

    /// Parse a comma-separated parameter list, assuming `(` has been consumed.
    fn read_params(&mut self) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        loop {
            self.skip_trivia();
            match self.peek() {
                None => bail!("unterminated parameter list"),
                Some(b')') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b',') => {
                    self.i += 1;
                }
                _ => out.push(self.read_value()?),
            }
        }
    }

    fn read_value(&mut self) -> Result<Value> {
        self.skip_trivia();
        match self.peek() {
            None => bail!("unexpected end of input in value"),
            Some(b'\'') => Ok(Value::Str(self.read_string()?)),
            Some(b'#') => {
                self.i += 1;
                let s = self.read_ident();
                Ok(Value::Ref(std::str::from_utf8(s)?.parse::<u32>()?))
            }
            Some(b'$') => {
                self.i += 1;
                Ok(Value::Null)
            }
            Some(b'*') => {
                self.i += 1;
                Ok(Value::Derived)
            }
            Some(b'(') => {
                self.i += 1;
                Ok(Value::List(self.read_params()?.into_boxed_slice()))
            }
            Some(b'.') => {
                self.i += 1;
                let s = self.read_ident();
                let v = String::from_utf8_lossy(s).into_owned();
                if self.peek() == Some(b'.') {
                    self.i += 1;
                }
                Ok(Value::Enum(v.into_boxed_str()))
            }
            Some(c) if c.is_ascii_digit() || c == b'+' || c == b'-' => self.read_number(),
            Some(_) => {
                // A typed parameter: `TYPENAME(value)`. The wrapper carries no information L0
                // needs (it is a select-type disambiguator), so unwrap to the inner value.
                let name = self.read_ident();
                if name.is_empty() {
                    bail!(
                        "unexpected byte {:?} at {}",
                        self.peek().map(char::from),
                        self.i
                    );
                }
                self.skip_trivia();
                if self.peek() == Some(b'(') {
                    self.i += 1;
                    let mut inner = self.read_params()?;
                    Ok(if inner.len() == 1 {
                        inner.remove(0)
                    } else {
                        Value::List(inner.into_boxed_slice())
                    })
                } else {
                    Ok(Value::Enum(
                        String::from_utf8_lossy(name).into_owned().into_boxed_str(),
                    ))
                }
            }
        }
    }
}

/// Read the HEADER section without parsing DATA. Cheap — used to route by schema before
/// committing to a full parse.
pub fn parse_header(bytes: &[u8]) -> Result<Header> {
    let mut h = Header::default();
    let end = memchr::memmem::find(bytes, b"DATA;").unwrap_or(bytes.len());
    let mut lx = Lexer::new(&bytes[..end]);

    loop {
        lx.skip_trivia();
        if lx.i >= lx.b.len() {
            break;
        }
        let name = lx.read_ident();
        if name.is_empty() {
            lx.i += 1;
            continue;
        }
        let name = String::from_utf8_lossy(name).to_ascii_uppercase();
        lx.skip_trivia();
        if lx.peek() != Some(b'(') {
            continue;
        }
        lx.i += 1;
        let Ok(args) = lx.read_params() else { break };
        match name.as_str() {
            "FILE_NAME" => {
                h.name = args
                    .first()
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                h.time_stamp = args
                    .get(1)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                // FILE_NAME(name, time_stamp, author[], organization[], preprocessor_version,
                //           originating_system, authorisation)
                h.preprocessor_version = args
                    .get(4)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                h.originating_system = args
                    .get(5)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
            }
            "FILE_SCHEMA" => {
                if let Some(list) = args.first().and_then(Value::as_list) {
                    h.schemas = list
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect();
                }
            }
            _ => {}
        }
    }
    Ok(h)
}

/// Parse a complete Part 21 file into a schema-agnostic entity table.
///
/// Malformed records are skipped and counted rather than aborting the parse: real-world CAD is
/// dirty, and one bad record must not cost the other 3.6 million.
pub fn parse(bytes: &[u8]) -> Result<(Header, EntityTable, ParseStats)> {
    let header = parse_header(bytes)?;
    let data_start = match memchr::memmem::find(bytes, b"DATA;") {
        Some(i) => i + 5,
        None => bail!("no DATA; section — not a Part 21 file"),
    };

    let mut stats = ParseStats {
        bytes: bytes.len(),
        ..Default::default()
    };
    // ~66 bytes/entity measured on Voron 2.4 (241,522,213 B / 3,638,856 entities). Pre-sizing
    // avoids a dozen reallocations of a multi-hundred-megabyte Vec.
    let mut table = EntityTable::with_capacity(bytes.len() / 66);
    let mut lx = Lexer::new(bytes);
    lx.i = data_start;

    loop {
        lx.skip_trivia();
        let Some(c) = lx.peek() else { break };
        if c != b'#' {
            if lx.b[lx.i..].starts_with(b"ENDSEC") {
                break;
            }
            // Not a record start and not the end marker: resynchronise at the next `;`.
            match memchr::memchr(b';', &lx.b[lx.i..]) {
                Some(off) => lx.i += off + 1,
                None => break,
            }
            continue;
        }

        let rec_start = lx.i;
        match parse_record(&mut lx, &mut table) {
            Ok(Some(complex)) => {
                stats.entities += 1;
                if complex {
                    stats.complex_entities += 1;
                }
            }
            Ok(None) => break,
            Err(_) => {
                stats.skipped += 1;
                // Resynchronise past this record so one malformation does not cascade.
                lx.i = rec_start;
                match memchr::memchr(b';', &lx.b[lx.i..]) {
                    Some(off) => lx.i += off + 1,
                    None => break,
                }
            }
        }
    }

    Ok((header, table, stats))
}

/// Parse one `#id = ... ;` record. Returns whether it was a complex instance.
fn parse_record(lx: &mut Lexer<'_>, table: &mut EntityTable) -> Result<Option<bool>> {
    debug_assert_eq!(lx.peek(), Some(b'#'));
    lx.i += 1;
    let id: u32 = std::str::from_utf8(lx.read_ident())?.parse()?;

    lx.skip_trivia();
    if lx.peek() != Some(b'=') {
        bail!("expected '=' after #{id}");
    }
    lx.i += 1;
    lx.skip_trivia();

    let mut complex = false;
    let (type_name, args) = if lx.peek() == Some(b'(') {
        // Complex instance: `#5=(A(..)B(..)C(..));`
        complex = true;
        lx.i += 1;
        let mut first_type: Option<String> = None;
        let mut all_args: Vec<Value> = Vec::new();
        loop {
            lx.skip_trivia();
            match lx.peek() {
                None => bail!("unterminated complex instance #{id}"),
                Some(b')') => {
                    lx.i += 1;
                    break;
                }
                _ => {
                    let n = lx.read_ident();
                    if n.is_empty() {
                        bail!("malformed complex instance #{id}");
                    }
                    let n = String::from_utf8_lossy(n).to_ascii_uppercase();
                    lx.skip_trivia();
                    if lx.peek() != Some(b'(') {
                        bail!("expected '(' in complex instance #{id}");
                    }
                    lx.i += 1;
                    let mut a = lx.read_params()?;
                    first_type.get_or_insert(n);
                    all_args.append(&mut a);
                }
            }
        }
        (first_type.unwrap_or_default(), all_args)
    } else {
        let n = lx.read_ident();
        if n.is_empty() {
            bail!("missing type name for #{id}");
        }
        let n = String::from_utf8_lossy(n).to_ascii_uppercase();
        lx.skip_trivia();
        if lx.peek() != Some(b'(') {
            bail!("expected '(' after type {n}");
        }
        lx.i += 1;
        let a = lx.read_params()?;
        (n, a)
    };

    lx.skip_trivia();
    if lx.peek() == Some(b';') {
        lx.i += 1;
    }

    let type_id = table.intern_type(&type_name);
    table.push(Entity {
        id,
        type_id,
        args: args.into_boxed_slice(),
        complex,
    });
    Ok(Some(complex))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINI: &str = r#"ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('mini.step','2026-08-05T00:00:00',(''),(''),'pp v1','Test System v1','');
FILE_SCHEMA (('AUTOMOTIVE_DESIGN { 1 0 10303 214 3 1 1 }'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=DIRECTION('',(0.,0.,1.));
#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);
#5=CYLINDRICAL_SURFACE('surf',#4,1.5);
#6=PLANE('',#4);
#7=ADVANCED_FACE('',(),#5,.T.);
#8=PRODUCT('M3x8 SHCS','M3x8 SHCS','',(#9));
#9=PRODUCT_CONTEXT('',#10,'mechanical');
#10=APPLICATION_CONTEXT('core data for automotive mechanical design processes');
ENDSEC;
END-ISO-10303-21;
"#;

    #[test]
    fn parses_header_fields() {
        let h = parse_header(MINI.as_bytes()).unwrap();
        assert_eq!(h.name, "mini.step");
        assert_eq!(h.originating_system, "Test System v1");
        assert_eq!(h.preprocessor_version, "pp v1");
        assert_eq!(h.schemas.len(), 1);
    }

    #[test]
    fn detects_ap214_from_the_schema_identifier() {
        let h = parse_header(MINI.as_bytes()).unwrap();
        assert_eq!(h.ap(), eir::SourceSchema::Ap214);
    }

    #[test]
    fn detects_ap203_and_ap242() {
        let mk = |s: &str| {
            let src = format!(
                "ISO-10303-21;\nHEADER;\nFILE_SCHEMA (('{s}'));\nENDSEC;\nDATA;\nENDSEC;\n"
            );
            parse_header(src.as_bytes()).unwrap().ap()
        };
        assert_eq!(mk("CONFIG_CONTROL_DESIGN"), eir::SourceSchema::Ap203);
        assert_eq!(
            mk("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING { 1 0 10303 442 3 1 4 }"),
            eir::SourceSchema::Ap242
        );
        assert_eq!(mk("SOMETHING_ELSE"), eir::SourceSchema::StepUnknown);
    }

    #[test]
    fn parses_entities_and_indexes_them_by_type() {
        let (_, t, s) = parse(MINI.as_bytes()).unwrap();
        assert_eq!(s.entities, 10);
        assert_eq!(s.skipped, 0);
        assert_eq!(t.count_of_type("CARTESIAN_POINT"), 1);
        assert_eq!(t.count_of_type("DIRECTION"), 2);
        assert_eq!(t.count_of_type("ADVANCED_FACE"), 1);
    }

    #[test]
    fn reads_the_cylinder_radius_straight_from_the_file() {
        // ADR-0003 in one assertion: the radius is data, not a derived quantity.
        let (_, t, _) = parse(MINI.as_bytes()).unwrap();
        let cyl = t.of_type("CYLINDRICAL_SURFACE").next().unwrap();
        assert_eq!(cyl.arg_str(0), Some("surf"));
        assert_eq!(cyl.arg_ref(1), Some(4));
        assert_eq!(cyl.arg_f64(2), Some(1.5));
    }

    #[test]
    fn resolves_refs_across_entities() {
        let (_, t, _) = parse(MINI.as_bytes()).unwrap();
        let ax = t.get(4).unwrap();
        assert_eq!(t.type_of(ax.arg_ref(1).unwrap()), Some("CARTESIAN_POINT"));
        let p = t.get(1).unwrap();
        assert_eq!(p.arg(1).unwrap().real_list().unwrap(), vec![0.0, 0.0, 0.0]);
    }

    #[test]
    fn parses_enums_and_nulls() {
        let (_, t, _) = parse(MINI.as_bytes()).unwrap();
        let face = t.of_type("ADVANCED_FACE").next().unwrap();
        assert_eq!(face.arg(3).unwrap().as_enum(), Some("T"));
        assert_eq!(face.arg(1).unwrap().as_list().unwrap().len(), 0);
    }

    #[test]
    fn handles_multiline_records() {
        // Real exporters wrap long argument lists across lines; `;`-splitting would break here.
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=THING('a',\n  (#2,\n   #3),\n  1.5);\nENDSEC;\n";
        let (_, t, s) = parse(src.as_bytes()).unwrap();
        assert_eq!(s.entities, 1);
        assert_eq!(
            t.get(1).unwrap().arg(1).unwrap().ref_list().unwrap(),
            vec![2, 3]
        );
    }

    #[test]
    fn handles_semicolons_and_escaped_quotes_inside_strings() {
        // The reason this is a grammar parser and not a `;` splitter.
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=THING('a;b''c',2);\n#2=OTHER('x');\nENDSEC;\n";
        let (_, t, s) = parse(src.as_bytes()).unwrap();
        assert_eq!(s.entities, 2);
        assert_eq!(t.get(1).unwrap().arg_str(0), Some("a;b'c"));
        assert_eq!(t.get(2).unwrap().arg_str(0), Some("x"));
    }

    #[test]
    fn skips_comments_anywhere() {
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n/* lead */\n#1=THING(/* mid */'a',1.);\nENDSEC;\n";
        let (_, t, s) = parse(src.as_bytes()).unwrap();
        assert_eq!(s.entities, 1);
        assert_eq!(t.get(1).unwrap().arg_str(0), Some("a"));
    }

    #[test]
    fn flattens_complex_instances() {
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=(NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.)LENGTH_UNIT());\nENDSEC;\n";
        let (_, t, s) = parse(src.as_bytes()).unwrap();
        assert_eq!(s.entities, 1);
        assert_eq!(s.complex_entities, 1);
        let e = t.get(1).unwrap();
        assert!(e.complex);
        assert_eq!(t.type_name(e.type_id), "NAMED_UNIT");
        assert_eq!(e.arg(1).unwrap().as_enum(), Some("MILLI"));
        assert_eq!(e.arg(2).unwrap().as_enum(), Some("METRE"));
    }

    #[test]
    fn a_malformed_record_does_not_abort_the_parse() {
        // Dirty CAD is the norm. One bad record must not cost the rest of the file.
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=GOOD('a');\n#2=BAD('unterminated;\n#3=GOOD('c');\nENDSEC;\n";
        let (_, t, s) = parse(src.as_bytes()).unwrap();
        assert!(s.skipped >= 1, "expected a skipped record, got {s:?}");
        assert!(t.get(1).is_some(), "records before the bad one survive");
    }

    #[test]
    fn parses_signed_and_exponent_reals() {
        let src = "ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\n#1=N(-2.5E-3,1.,+4,0.);\nENDSEC;\n";
        let (_, t, _) = parse(src.as_bytes()).unwrap();
        let e = t.get(1).unwrap();
        assert_eq!(e.arg_f64(0), Some(-0.0025));
        assert_eq!(e.arg_f64(1), Some(1.0));
        assert_eq!(e.arg_f64(2), Some(4.0));
    }

    #[test]
    fn type_histogram_is_sorted_and_deterministic() {
        let (_, t, _) = parse(MINI.as_bytes()).unwrap();
        let h = t.type_histogram();
        assert_eq!(h[0], ("DIRECTION", 2));
        assert_eq!(t.type_histogram(), h);
    }
}
