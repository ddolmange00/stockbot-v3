//! The names a table may read and what each is (design §5-0, §6; the predicate table
//! `docs/research/2026-10-14-feature-predicates.md`).
//!
//! One namespace. A **value** is a feature-layer column (a number, a code or a kernel's
//! verdict), an axis parameter or a judgment-state value. A **predicate** is what a row reads:
//! either *defined* — a guard-language expression over values, where every comparison lives —
//! or *supplied* directly as a boolean column (a feature kernel's ordered-pattern verdict, a
//! judgment-state flag). Each predicate states what its U means ([`UnknownMeaning`]).
//!
//! Definitions are type-checked against the values' declared types when the catalogue is
//! built, so a mistyped definition is refused before any table is loaded.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};
use stock_strategy::eval::{
    Binder, Column, ColumnInput, EvalError, Program, UndeclaredCause, ValueType,
};

use crate::error::JudgeError;

/// What the U of a predicate means (design §6; the code that chose it today is kept).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum UnknownMeaning {
    /// The machine stops at the row: UNJUDGED with the undecidable atoms, and no row below it
    /// is read.
    Hold,
    /// False by definition: an absent input means the thing did not happen.
    Skip,
    /// False, with the cause kept (the `<judgement>:<cause>` notes, `INPUT_*` family).
    SkipNote,
}

impl UnknownMeaning {
    /// Stable spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Skip => "skip",
            Self::SkipNote => "skip+note",
        }
    }
}

/// What kind of name a catalogue entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NameKind {
    /// A feature-layer column.
    Feature,
    /// An axis parameter, resolved per subject before the tick.
    Param,
    /// A judgment-state value.
    State,
    /// A predicate — what a row reads.
    Predicate,
}

/// A value a predicate definition reads, as the catalogue bound it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueRef {
    /// The value's name.
    pub name: String,
    /// Feature, parameter or state value.
    pub kind: NameKind,
}

/// The reason-code registry a table is loaded against (84's `stock-reasons`,
/// STAGE-BOUNDARIES §5): a code it does not hold is refused at load.
pub trait CodeCatalogue {
    /// Whether `code` is registered for the machine family `owner`, under that owner or as the
    /// same meaning (`same_as`) under another.
    fn knows(&self, owner: &str, code: &str) -> bool;
}

/// One predicate of the catalogue.
#[derive(Clone, Debug)]
pub struct Predicate {
    name: String,
    definition: Option<Program<ValueRef>>,
    unknown: UnknownMeaning,
    protective_skip_basis: Option<String>,
    under_not: Option<String>,
    exit_hold_basis: Option<String>,
}

impl Predicate {
    /// The predicate's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The guard expression over values; `None` for a predicate supplied as a column.
    pub fn definition(&self) -> Option<&Program<ValueRef>> {
        self.definition.as_ref()
    }

    /// What its U means.
    pub fn unknown(&self) -> UnknownMeaning {
        self.unknown
    }

    /// Why a protective trigger may read this predicate's U as false (design §9-5): a
    /// canonical rule that says "unknown = does not fire". `None` for every other predicate.
    pub fn protective_skip_basis(&self) -> Option<&str> {
        self.protective_skip_basis.as_deref()
    }

    /// Why an acting row may read this predicate under `NOT` though its U reads as false
    /// there (and so as true): the safe side of an unknown, or why it cannot be unknown (a
    /// judgment state the host always knows). `None` for a predicate no acting row negates.
    pub fn under_not(&self) -> Option<&str> {
        self.under_not.as_deref()
    }

    /// Why this predicate may hold a sell while its input is unknown (`hold`, property 12): the
    /// tag held the same sell on the same unknown. `None` for every other predicate — a sell
    /// row reading it unknown would be held where the tag let the sell go.
    pub fn exit_hold_basis(&self) -> Option<&str> {
        self.exit_hold_basis.as_deref()
    }

    /// The parameters the definition reads, in the definition's input order.
    pub fn params(&self) -> impl Iterator<Item = &str> {
        self.definition
            .iter()
            .flat_map(|program| program.bindings())
            .filter(|bound| bound.kind == NameKind::Param)
            .map(|bound| bound.name.as_str())
    }
}

/// The catalogue one set of tables is loaded against. Built by [`CatalogueBuilder`].
#[derive(Clone, Debug)]
pub struct Catalogue {
    values: BTreeMap<String, (NameKind, ValueType)>,
    predicates: BTreeMap<String, Predicate>,
    levels: BTreeSet<String>,
    hash: String,
}

impl Catalogue {
    /// An empty builder.
    pub fn builder() -> CatalogueBuilder {
        CatalogueBuilder::default()
    }

    /// The predicate named `name`.
    pub fn predicate(&self, name: &str) -> Option<&Predicate> {
        self.predicates.get(name)
    }

    /// Every predicate, by name.
    pub fn predicates(&self) -> impl Iterator<Item = &Predicate> {
        self.predicates.values()
    }

    /// The value named `name`: its kind and type.
    pub fn value(&self, name: &str) -> Option<(NameKind, ValueType)> {
        self.values.get(name).copied()
    }

    /// Whether the level function `name` is provided.
    pub fn has_level(&self, name: &str) -> bool {
        self.levels.contains(name)
    }

    /// The SHA-256 (hex) of everything a decision reads from the catalogue: every value with
    /// its kind and type, every predicate with its definition, U meaning and basis, every level
    /// function. One input of the decision fingerprint.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// The binder of a row condition: predicate names only.
    pub(crate) fn predicate_binder(&self) -> PredicateBinder<'_> {
        PredicateBinder(self)
    }
}

/// Builds a [`Catalogue`]; every refusal is reported by [`CatalogueBuilder::build`].
#[derive(Clone, Debug, Default)]
pub struct CatalogueBuilder {
    values: Vec<(String, NameKind, ValueType)>,
    predicates: Vec<(String, Option<String>, UnknownMeaning)>,
    bases: Vec<(String, String)>,
    negations: Vec<(String, String)>,
    holds: Vec<(String, String)>,
    levels: Vec<String>,
}

impl CatalogueBuilder {
    /// A feature-layer column.
    pub fn feature(mut self, name: &str, ty: ValueType) -> CatalogueBuilder {
        self.values.push((name.to_owned(), NameKind::Feature, ty));
        self
    }

    /// An axis parameter.
    pub fn param(mut self, name: &str, ty: ValueType) -> CatalogueBuilder {
        self.values.push((name.to_owned(), NameKind::Param, ty));
        self
    }

    /// A judgment-state value.
    pub fn state(mut self, name: &str, ty: ValueType) -> CatalogueBuilder {
        self.values.push((name.to_owned(), NameKind::State, ty));
        self
    }

    /// A predicate defined by a guard expression over values.
    pub fn defined(
        mut self,
        name: &str,
        definition: &str,
        unknown: UnknownMeaning,
    ) -> CatalogueBuilder {
        self.predicates
            .push((name.to_owned(), Some(definition.to_owned()), unknown));
        self
    }

    /// A predicate supplied directly as a boolean column.
    pub fn supplied(mut self, name: &str, unknown: UnknownMeaning) -> CatalogueBuilder {
        self.predicates.push((name.to_owned(), None, unknown));
        self
    }

    /// The canonical rule that lets a protective trigger read `predicate`'s U as false.
    pub fn protective_skip_basis(mut self, predicate: &str, basis: &str) -> CatalogueBuilder {
        self.bases.push((predicate.to_owned(), basis.to_owned()));
        self
    }

    /// Why an acting row may read `predicate` under `NOT` (property 10).
    pub fn under_not(mut self, predicate: &str, basis: &str) -> CatalogueBuilder {
        self.negations
            .push((predicate.to_owned(), basis.to_owned()));
        self
    }

    /// Why `predicate` may hold a sell while unknown (property 12).
    pub fn exit_hold_basis(mut self, predicate: &str, basis: &str) -> CatalogueBuilder {
        self.holds.push((predicate.to_owned(), basis.to_owned()));
        self
    }

    /// A level function the effector provides (design §7-2).
    pub fn level(mut self, name: &str) -> CatalogueBuilder {
        self.levels.push(name.to_owned());
        self
    }

    /// The catalogue: every name once, every definition compiled over values and type-checked
    /// against their declared types, every basis on a known predicate.
    pub fn build(self) -> Result<Catalogue, JudgeError> {
        let mut values = BTreeMap::new();
        let mut names = BTreeSet::new();
        for (name, kind, ty) in self.values {
            if !names.insert(name.clone()) {
                return Err(JudgeError::NameCollision { name });
            }
            values.insert(name, (kind, ty));
        }
        for (name, _, _) in &self.predicates {
            if !names.insert(name.clone()) {
                return Err(JudgeError::NameCollision { name: name.clone() });
            }
        }
        let mut bases: BTreeMap<String, String> = BTreeMap::new();
        for (predicate, basis) in self.bases {
            if !self
                .predicates
                .iter()
                .any(|(name, _, _)| *name == predicate)
            {
                return Err(JudgeError::Document(format!(
                    "a protective skip basis names `{predicate}`, which is no predicate"
                )));
            }
            bases.insert(predicate, basis);
        }
        let mut negations: BTreeMap<String, String> = BTreeMap::new();
        for (predicate, basis) in self.negations {
            if !self
                .predicates
                .iter()
                .any(|(name, _, _)| *name == predicate)
            {
                return Err(JudgeError::Document(format!(
                    "an under-NOT basis names `{predicate}`, which is no predicate"
                )));
            }
            negations.insert(predicate, basis);
        }
        let mut holds: BTreeMap<String, String> = BTreeMap::new();
        for (predicate, basis) in self.holds {
            if !self
                .predicates
                .iter()
                .any(|(name, _, _)| *name == predicate)
            {
                return Err(JudgeError::Document(format!(
                    "an exit hold basis names `{predicate}`, which is no predicate"
                )));
            }
            holds.insert(predicate, basis);
        }
        let binder = ValueBinder(&values);
        let mut predicates = BTreeMap::new();
        for (name, definition, unknown) in self.predicates {
            let definition = match definition {
                None => None,
                Some(source) => Some(
                    compile_definition(&source, &binder, &values)
                        .map_err(|error| error.in_predicate(&name))?,
                ),
            };
            let protective_skip_basis = bases.remove(&name);
            let under_not = negations.remove(&name);
            let exit_hold_basis = holds.remove(&name);
            predicates.insert(
                name.clone(),
                Predicate {
                    name,
                    definition,
                    unknown,
                    protective_skip_basis,
                    under_not,
                    exit_hold_basis,
                },
            );
        }
        let levels: BTreeSet<String> = self.levels.into_iter().collect();
        let hash = catalogue_hash(&values, &predicates, &levels);
        Ok(Catalogue {
            values,
            predicates,
            levels,
            hash,
        })
    }
}

/// Compiles a definition and type-checks it against the values' declared types: evaluating
/// it over zero subjects with one empty column of each input's declared type refuses a use
/// that disagrees with the type (`INPUT_TYPE_MISMATCH`).
fn compile_definition(
    source: &str,
    binder: &ValueBinder<'_>,
    values: &BTreeMap<String, (NameKind, ValueType)>,
) -> Result<Program<ValueRef>, JudgeError> {
    let program = Program::compile_with(source, binder)?;
    let empty = program
        .inputs()
        .iter()
        .map(|name| {
            let column = match values.get(name).map(|(_, ty)| *ty) {
                Some(ValueType::Number) => Column::Number(Vec::new()),
                Some(ValueType::Code) => Column::Code(Vec::new()),
                Some(ValueType::Bool) | None => Column::Bool(Vec::new()),
            };
            (name.clone(), column)
        })
        .collect::<Vec<_>>();
    let input = ColumnInput::new(0, empty)?;
    program.evaluate_columns(&input)?;
    Ok(program)
}

fn catalogue_hash(
    values: &BTreeMap<String, (NameKind, ValueType)>,
    predicates: &BTreeMap<String, Predicate>,
    levels: &BTreeSet<String>,
) -> String {
    let mut hasher = Sha256::new();
    for (name, (kind, ty)) in values {
        hasher.update(format!(
            "value\u{1f}{name}\u{1f}{kind:?}\u{1f}{}\u{1e}",
            ty.code()
        ));
    }
    for predicate in predicates.values() {
        hasher.update(format!(
            "predicate\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1e}",
            predicate.name,
            predicate
                .definition
                .as_ref()
                .map_or("", |program| program.source()),
            predicate.unknown.code(),
            predicate.protective_skip_basis.as_deref().unwrap_or(""),
            predicate.under_not.as_deref().unwrap_or(""),
            predicate.exit_hold_basis.as_deref().unwrap_or("")
        ));
    }
    for level in levels {
        hasher.update(format!("level\u{1f}{level}\u{1e}"));
    }
    hex::encode(hasher.finalize())
}

fn not_in_catalogue(identifier: &str, offset: usize) -> EvalError {
    EvalError::UndeclaredInput {
        identifier: identifier.to_owned(),
        offset,
        cause: UndeclaredCause::NotInCatalog,
    }
}

/// Binds a predicate definition's names: values only (features, parameters, state values).
struct ValueBinder<'c>(&'c BTreeMap<String, (NameKind, ValueType)>);

impl Binder for ValueBinder<'_> {
    type Bound = ValueRef;

    fn bind(&self, identifier: &str, offset: usize) -> Result<ValueRef, EvalError> {
        match self.0.get(identifier) {
            Some((kind, _)) => Ok(ValueRef {
                name: identifier.to_owned(),
                kind: *kind,
            }),
            None => Err(not_in_catalogue(identifier, offset)),
        }
    }
}

/// Binds a row condition's names: predicates only — a feature, parameter or state value named
/// in a row is refused (design §5-0: comparisons and numbers do not belong in rows).
pub(crate) struct PredicateBinder<'c>(&'c Catalogue);

impl Binder for PredicateBinder<'_> {
    type Bound = String;

    fn bind(&self, identifier: &str, offset: usize) -> Result<String, EvalError> {
        if self.0.predicates.contains_key(identifier) {
            Ok(identifier.to_owned())
        } else {
            Err(not_in_catalogue(identifier, offset))
        }
    }
}

// ── the catalogue document ──────────────────────────────────────────────────

/// The catalogue as data (`strategies/judge/catalogue.toml`): one `[[value]]` per feature,
/// parameter and judgment-state value, one `[[predicate]]` per predicate, one `[[level]]` per
/// level function. `owner` and `note` are for people (the feature layer's or the judgment
/// layer's name); the loader reads what decides.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogueDoc {
    catalogue: CatalogueHeader,
    #[serde(default)]
    value: Vec<ValueDoc>,
    #[serde(default)]
    predicate: Vec<PredicateDoc>,
    #[serde(default)]
    level: Vec<LevelDoc>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogueHeader {
    version: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ValueDoc {
    name: String,
    kind: String,
    #[serde(rename = "type")]
    ty: String,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PredicateDoc {
    name: String,
    #[serde(default)]
    definition: Option<String>,
    unknown: String,
    #[serde(default)]
    protective_skip_basis: Option<String>,
    #[serde(default)]
    under_not: Option<String>,
    #[serde(default)]
    exit_hold_basis: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelDoc {
    name: String,
    #[serde(default)]
    note: Option<String>,
}

impl Catalogue {
    /// Loads the catalogue document (`strategies/judge/catalogue.toml`) through the builder:
    /// the same refusals as [`CatalogueBuilder::build`], and a kind, type or U meaning the
    /// document misspells.
    pub fn load(source: &str) -> Result<Catalogue, JudgeError> {
        let doc: CatalogueDoc =
            toml::from_str(source).map_err(|error| JudgeError::Document(error.to_string()))?;
        let _ = (&doc.catalogue.version, &doc.level);
        let mut builder = Catalogue::builder();
        for value in &doc.value {
            let _ = (&value.owner, &value.note);
            let ty = match value.ty.as_str() {
                "bool" => ValueType::Bool,
                "number" => ValueType::Number,
                "code" => ValueType::Code,
                other => {
                    return Err(JudgeError::Document(format!(
                        "value `{}` has type `{other}`: bool, number or code",
                        value.name
                    )));
                }
            };
            builder = match value.kind.as_str() {
                "feature" => builder.feature(&value.name, ty),
                "param" => builder.param(&value.name, ty),
                "state" => builder.state(&value.name, ty),
                other => {
                    return Err(JudgeError::Document(format!(
                        "value `{}` has kind `{other}`: feature, param or state",
                        value.name
                    )));
                }
            };
        }
        for predicate in &doc.predicate {
            let _ = (&predicate.owner, &predicate.note);
            let unknown = match predicate.unknown.as_str() {
                "hold" => UnknownMeaning::Hold,
                "skip" => UnknownMeaning::Skip,
                "skip+note" => UnknownMeaning::SkipNote,
                other => {
                    return Err(JudgeError::Document(format!(
                        "predicate `{}` has U meaning `{other}`: hold, skip or skip+note",
                        predicate.name
                    )));
                }
            };
            builder = match &predicate.definition {
                Some(definition) => builder.defined(&predicate.name, definition, unknown),
                None => builder.supplied(&predicate.name, unknown),
            };
            if let Some(basis) = &predicate.protective_skip_basis {
                builder = builder.protective_skip_basis(&predicate.name, basis);
            }
            if let Some(basis) = &predicate.under_not {
                builder = builder.under_not(&predicate.name, basis);
            }
            if let Some(basis) = &predicate.exit_hold_basis {
                builder = builder.exit_hold_basis(&predicate.name, basis);
            }
        }
        for level in &doc.level {
            let _ = &level.note;
            builder = builder.level(&level.name);
        }
        builder.build()
    }
}
