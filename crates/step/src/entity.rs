//! The schema-agnostic entity table.

use rustc_hash::FxHashMap;

/// A Part 21 parameter value.
///
/// `Box<str>` and `Box<[Value]>` rather than `String`/`Vec` because the table holds millions of
/// these (3.6 M entities in one Voron file) and the spare capacity word in `Vec` is pure
/// overhead once parsing is done.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `#123`
    Ref(u32),
    Int(i64),
    Real(f64),
    /// `'text'`, with `''` already unescaped.
    Str(Box<str>),
    /// `.ENUM.` with the dots stripped. `.T.`/`.F.` also land here.
    Enum(Box<str>),
    List(Box<[Value]>),
    /// `$` — unset.
    Null,
    /// `*` — inherited/derived in a subtype.
    Derived,
}

impl Value {
    pub fn as_ref_id(&self) -> Option<u32> {
        match self {
            Value::Ref(r) => Some(*r),
            _ => None,
        }
    }

    /// Numeric coercion. Part 21 writes `1.` for reals but integer-valued parameters appear as
    /// bare integers, and some exporters are inconsistent about which they use for the same
    /// field — so anything numeric answers here.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Real(v) => Some(*v),
            Value::Int(v) => Some(*v as f64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_enum(&self) -> Option<&str> {
        match self {
            Value::Enum(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(l) => Some(l),
            _ => None,
        }
    }

    /// A list of `#refs`, ignoring anything else in the list.
    pub fn ref_list(&self) -> Option<Vec<u32>> {
        self.as_list()
            .map(|l| l.iter().filter_map(Value::as_ref_id).collect())
    }

    /// A list of reals — e.g. the coordinates of a `CARTESIAN_POINT`.
    pub fn real_list(&self) -> Option<Vec<f64>> {
        self.as_list()
            .map(|l| l.iter().filter_map(Value::as_f64).collect())
    }
}

/// One parsed record: `#id = TYPE(args...);`
///
/// A *complex* instance (`#5=(A(..)B(..))`) is stored as its first constituent type with all
/// constituents' arguments concatenated, and `complex` set. Complex instances appear mainly in
/// unit declarations, where this flattening is exactly what a reader wants.
#[derive(Debug, Clone)]
pub struct Entity {
    pub id: u32,
    /// Index into [`EntityTable::type_names`].
    pub type_id: u32,
    pub args: Box<[Value]>,
    pub complex: bool,
}

impl Entity {
    pub fn arg(&self, i: usize) -> Option<&Value> {
        self.args.get(i)
    }

    pub fn arg_f64(&self, i: usize) -> Option<f64> {
        self.arg(i).and_then(Value::as_f64)
    }

    pub fn arg_ref(&self, i: usize) -> Option<u32> {
        self.arg(i).and_then(Value::as_ref_id)
    }

    pub fn arg_str(&self, i: usize) -> Option<&str> {
        self.arg(i).and_then(Value::as_str)
    }
}

/// All entities in a Part 21 DATA section, indexed by `#id`.
#[derive(Debug, Default)]
pub struct EntityTable {
    entities: Vec<Entity>,
    /// `#id` → index into `entities`. Part 21 ids are sparse, so a map rather than a dense Vec.
    by_id: FxHashMap<u32, u32>,
    pub type_names: Vec<String>,
    type_ids: FxHashMap<String, u32>,
    /// `type_id` → indices into `entities`. Built once, because every pass wants
    /// "all `ADVANCED_FACE`" and scanning 3.6 M entities per query is not viable.
    by_type: FxHashMap<u32, Vec<u32>>,
}

impl EntityTable {
    pub fn with_capacity(n: usize) -> Self {
        EntityTable {
            entities: Vec::with_capacity(n),
            ..Default::default()
        }
    }

    pub(crate) fn intern_type(&mut self, name: &str) -> u32 {
        if let Some(id) = self.type_ids.get(name) {
            return *id;
        }
        let id = self.type_names.len() as u32;
        self.type_names.push(name.to_owned());
        self.type_ids.insert(name.to_owned(), id);
        id
    }

    pub(crate) fn push(&mut self, e: Entity) {
        let idx = self.entities.len() as u32;
        self.by_id.insert(e.id, idx);
        self.by_type.entry(e.type_id).or_default().push(idx);
        self.entities.push(e);
    }

    pub fn len(&self) -> usize {
        self.entities.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&Entity> {
        self.by_id.get(&id).map(|&i| &self.entities[i as usize])
    }

    pub fn type_name(&self, type_id: u32) -> &str {
        self.type_names
            .get(type_id as usize)
            .map_or("<unknown>", |s| s.as_str())
    }

    /// Type name of the entity a ref points at — the workhorse for dispatching on geometry kind.
    pub fn type_of(&self, id: u32) -> Option<&str> {
        self.get(id).map(|e| self.type_name(e.type_id))
    }

    pub fn type_id_of_name(&self, name: &str) -> Option<u32> {
        self.type_ids.get(name).copied()
    }

    /// Every entity of a given type, in file order.
    pub fn of_type(&self, name: &str) -> impl Iterator<Item = &Entity> {
        let idxs = self
            .type_id_of_name(name)
            .and_then(|t| self.by_type.get(&t));
        idxs.into_iter()
            .flatten()
            .map(move |&i| &self.entities[i as usize])
    }

    pub fn count_of_type(&self, name: &str) -> usize {
        self.type_id_of_name(name)
            .and_then(|t| self.by_type.get(&t))
            .map_or(0, Vec::len)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Entity> {
        self.entities.iter()
    }

    /// `(type name, count)` over the whole table, descending. Used to report a file's entity mix.
    pub fn type_histogram(&self) -> Vec<(&str, usize)> {
        let mut v: Vec<_> = self
            .by_type
            .iter()
            .map(|(&t, ids)| (self.type_name(t), ids.len()))
            .collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        v
    }
}
