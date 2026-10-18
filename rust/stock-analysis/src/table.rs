//! Rows ↔ Arrow for the analysis datasets, addressed by column **name**.
//!
//! A row is built by name against the dataset's registered schema, so a column added to or
//! renamed in `stock_lake::analysis_schema` cannot silently shift the others: an unknown name is
//! refused and a missing non-nullable value is refused before the batch reaches the lake.

use std::collections::HashMap;
use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, BooleanArray, BooleanBuilder, Date32Array, Date32Builder, Float64Array,
    Float64Builder, Int32Array, Int32Builder, Int64Array, Int64Builder, ListArray, ListBuilder,
    RecordBatch, StringArray, StringBuilder, UInt32Array, UInt32Builder,
};
use arrow::datatypes::{DataType, Schema, SchemaRef};

use crate::error::{Result, invalid};

/// One value of one column.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    /// Absent — the source did not state it, or it could not be derived.
    Null,
    /// `Utf8`.
    Str(String),
    /// `Float64` (must be finite; a non-finite value is written as absent).
    F64(f64),
    /// `Int64`.
    I64(i64),
    /// `Int32`.
    I32(i32),
    /// `UInt32`.
    U32(u32),
    /// `Date32` (days since 1970-01-01).
    Date(i32),
    /// `Boolean`.
    Bool(bool),
    /// `List<Utf8>`.
    StrList(Vec<String>),
    /// `List<Float64>`.
    F64List(Vec<Option<f64>>),
}

impl Cell {
    /// `Some(text)` as a string cell, `None` as absent.
    pub fn opt_str(value: Option<impl Into<String>>) -> Cell {
        value.map_or(Cell::Null, |text| Cell::Str(text.into()))
    }

    /// A finite number, absent otherwise (`NaN`/`inf` are never written as values).
    pub fn opt_f64(value: Option<f64>) -> Cell {
        match value {
            Some(v) if v.is_finite() => Cell::F64(v),
            _ => Cell::Null,
        }
    }

    /// `Some(n)` as an `Int32` cell.
    pub fn opt_i32(value: Option<i32>) -> Cell {
        value.map_or(Cell::Null, Cell::I32)
    }

    /// `Some(n)` as an `Int64` cell.
    pub fn opt_i64(value: Option<i64>) -> Cell {
        value.map_or(Cell::Null, Cell::I64)
    }

    /// `Some(day)` as a `Date32` cell.
    pub fn opt_date(value: Option<i32>) -> Cell {
        value.map_or(Cell::Null, Cell::Date)
    }

    /// `Some(b)` as a `Boolean` cell.
    pub fn opt_bool(value: Option<bool>) -> Cell {
        value.map_or(Cell::Null, Cell::Bool)
    }
}

/// A dataset schema with its column index, the unit rows are built against.
#[derive(Clone, Debug)]
pub struct Table {
    schema: SchemaRef,
    index: HashMap<String, usize>,
}

impl Table {
    /// Binds `schema`.
    pub fn new(schema: Schema) -> Table {
        let index = schema
            .fields()
            .iter()
            .enumerate()
            .map(|(i, field)| (field.name().clone(), i))
            .collect();
        Table {
            schema: Arc::new(schema),
            index,
        }
    }

    /// The bound schema.
    pub fn schema(&self) -> &SchemaRef {
        &self.schema
    }

    /// An all-absent row.
    pub fn row(&self) -> Vec<Cell> {
        vec![Cell::Null; self.schema.fields().len()]
    }

    /// Sets `name` in `row`. An unknown column is a programming error and is refused.
    pub fn set(&self, row: &mut [Cell], name: &str, cell: Cell) -> Result<()> {
        let Some(&i) = self.index.get(name) else {
            return Err(invalid(format!("unknown column {name:?}")));
        };
        row[i] = cell;
        Ok(())
    }

    /// Encodes `rows` as one batch of the bound schema.
    pub fn batch(&self, rows: &[Vec<Cell>]) -> Result<RecordBatch> {
        let mut columns: Vec<ArrayRef> = Vec::with_capacity(self.schema.fields().len());
        for (i, field) in self.schema.fields().iter().enumerate() {
            let name = field.name();
            let nullable = field.is_nullable();
            let check_null = |r: usize| -> Result<()> {
                if nullable {
                    Ok(())
                } else {
                    Err(invalid(format!(
                        "rows[{r}].{name}: NULL in a non-nullable column"
                    )))
                }
            };
            let wrong = |r: usize, cell: &Cell| {
                invalid(format!(
                    "rows[{r}].{name}: {cell:?} does not fit {:?}",
                    field.data_type()
                ))
            };
            let array: ArrayRef = match field.data_type() {
                DataType::Utf8 => {
                    let mut b = StringBuilder::with_capacity(rows.len(), rows.len() * 8);
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append_null();
                            }
                            Cell::Str(text) => b.append_value(text),
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::Float64 => {
                    let mut b = Float64Builder::with_capacity(rows.len());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append_null();
                            }
                            Cell::F64(v) if v.is_finite() => b.append_value(*v),
                            Cell::F64(_) => {
                                check_null(r)?;
                                b.append_null();
                            }
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::Int64 => {
                    let mut b = Int64Builder::with_capacity(rows.len());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append_null();
                            }
                            Cell::I64(v) => b.append_value(*v),
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::Int32 => {
                    let mut b = Int32Builder::with_capacity(rows.len());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append_null();
                            }
                            Cell::I32(v) => b.append_value(*v),
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::UInt32 => {
                    let mut b = UInt32Builder::with_capacity(rows.len());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append_null();
                            }
                            Cell::U32(v) => b.append_value(*v),
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::Date32 => {
                    let mut b = Date32Builder::with_capacity(rows.len());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append_null();
                            }
                            Cell::Date(v) => b.append_value(*v),
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::Boolean => {
                    let mut b = BooleanBuilder::with_capacity(rows.len());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append_null();
                            }
                            Cell::Bool(v) => b.append_value(*v),
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::List(item) if item.data_type() == &DataType::Utf8 => {
                    let mut b = ListBuilder::new(StringBuilder::new()).with_field(item.clone());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append(false);
                            }
                            Cell::StrList(values) => {
                                for value in values {
                                    b.values().append_value(value);
                                }
                                b.append(true);
                            }
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                DataType::List(item) if item.data_type() == &DataType::Float64 => {
                    let mut b = ListBuilder::new(Float64Builder::new()).with_field(item.clone());
                    for (r, row) in rows.iter().enumerate() {
                        match &row[i] {
                            Cell::Null => {
                                check_null(r)?;
                                b.append(false);
                            }
                            Cell::F64List(values) => {
                                for value in values {
                                    match value {
                                        Some(v) if v.is_finite() => b.values().append_value(*v),
                                        _ => b.values().append_null(),
                                    }
                                }
                                b.append(true);
                            }
                            other => return Err(wrong(r, other)),
                        }
                    }
                    Arc::new(b.finish())
                }
                other => {
                    return Err(invalid(format!(
                        "column {name}: type {other:?} has no row encoder"
                    )));
                }
            };
            columns.push(array);
        }
        Ok(RecordBatch::try_new(self.schema.clone(), columns)?)
    }
}

/// The `row_key` of a row whose identity has parts some rows do not have (`statements.v1`,
/// `sec_facts.v1`, `consensus.v1`): each present part `<byte length>:<text>`, an absent one `-`,
/// joined by `|`.
///
/// The lake refuses a NULL in any key column (`stock_lake::error::LakeError::NullKey` — a null
/// key is not a key), and these identities hold parts that are absent by the row's kind: a fiscal
/// year's quarter, an instant's start, an estimate's firm. The key states the absence instead of
/// leaving the column NULL. The length prefix keeps it injective: a present `-`, or a `|` inside a
/// firm's name, renders differently from any other parts.
pub fn row_key(parts: &[Option<&str>]) -> String {
    let mut key = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            key.push('|');
        }
        match part {
            Some(text) => {
                key.push_str(&text.len().to_string());
                key.push(':');
                key.push_str(text);
            }
            None => key.push('-'),
        }
    }
    key
}

// ── reading ─────────────────────────────────────────────────────────────────

/// Column `name` of `batch` as array type `T`, or why not.
pub fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> Result<&'a T> {
    batch
        .column_by_name(name)
        .ok_or_else(|| invalid(format!("column {name:?} missing")))?
        .as_any()
        .downcast_ref::<T>()
        .ok_or_else(|| invalid(format!("column {name:?} does not have the contracted type")))
}

/// Text at `i`, absent when NULL.
pub fn opt_str(array: &StringArray, i: usize) -> Option<&str> {
    (!array.is_null(i)).then(|| array.value(i))
}

/// Number at `i`, absent when NULL.
pub fn opt_f64(array: &Float64Array, i: usize) -> Option<f64> {
    (!array.is_null(i)).then(|| array.value(i))
}

/// `Int64` at `i`, absent when NULL.
pub fn opt_i64(array: &Int64Array, i: usize) -> Option<i64> {
    (!array.is_null(i)).then(|| array.value(i))
}

/// `Int32` at `i`, absent when NULL.
pub fn opt_i32(array: &Int32Array, i: usize) -> Option<i32> {
    (!array.is_null(i)).then(|| array.value(i))
}

/// `Date32` at `i`, absent when NULL.
pub fn opt_date(array: &Date32Array, i: usize) -> Option<i32> {
    (!array.is_null(i)).then(|| array.value(i))
}

/// `Boolean` at `i`, absent when NULL.
pub fn opt_bool(array: &BooleanArray, i: usize) -> Option<bool> {
    (!array.is_null(i)).then(|| array.value(i))
}

/// `UInt32` at `i` (the column is non-nullable where this is used).
pub fn u32_at(array: &UInt32Array, i: usize) -> u32 {
    array.value(i)
}

/// `List<Utf8>` at `i` (empty when NULL).
pub fn str_list(array: &ListArray, i: usize) -> Vec<String> {
    if array.is_null(i) {
        return Vec::new();
    }
    let values = array.value(i);
    values
        .as_any()
        .downcast_ref::<StringArray>()
        .map(|items| {
            (0..items.len())
                .filter(|&j| !items.is_null(j))
                .map(|j| items.value(j).to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// `List<Float64>` at `i` (empty when NULL).
pub fn f64_list(array: &ListArray, i: usize) -> Vec<Option<f64>> {
    if array.is_null(i) {
        return Vec::new();
    }
    let values = array.value(i);
    values
        .as_any()
        .downcast_ref::<Float64Array>()
        .map(|items| (0..items.len()).map(|j| opt_f64(items, j)).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::row_key;

    /// An absent part is `-`, a present one length-prefixed: no two part lists share a key.
    #[test]
    fn a_row_key_states_absent_parts_and_never_collides() {
        assert_eq!(row_key(&[Some("FY"), None, Some("eps")]), "2:FY|-|3:eps");
        let keys = [
            row_key(&[None, Some("b")]),
            row_key(&[Some("-"), Some("b")]),
            row_key(&[Some(""), Some("b")]),
            row_key(&[Some("a|1:b"), None]),
            row_key(&[Some("a"), Some("b"), None]),
            row_key(&[Some("a"), Some("b")]),
        ];
        let distinct: std::collections::BTreeSet<&String> = keys.iter().collect();
        assert_eq!(distinct.len(), keys.len(), "{keys:?}");
    }

    /// Every tag `sec_facts.v1` keeps — the statements' lines, the company analysis's research tags
    /// (`sec_facts::RESEARCH_TAGS`, T4.1) and the cover page's shares — gives its own key in each
    /// unit and shape it is filed in (an instant without a start, a period with one), so a filing's
    /// facts of two tags never share a key.
    #[test]
    fn every_kept_sec_fact_tag_has_its_own_row_key() {
        let mut tags: Vec<(&str, &str)> = crate::statements::us::US_GAAP
            .iter()
            .flat_map(|(_, tags)| tags.iter().map(|tag| ("us-gaap", *tag)))
            .collect();
        tags.extend(
            crate::sec_facts::RESEARCH_TAGS
                .iter()
                .map(|tag| ("us-gaap", *tag)),
        );
        tags.push(("dei", crate::sec_facts::DEI_SHARES));
        tags.sort_unstable();
        tags.dedup();
        let mut keys: Vec<String> = Vec::new();
        for &(taxonomy, tag) in &tags {
            for unit in ["USD", "USD/shares", "shares"] {
                for start in [None, Some("2024-09-29")] {
                    keys.push(row_key(&[
                        Some(taxonomy),
                        Some(tag),
                        Some(unit),
                        start,
                        Some("2025-09-27"),
                        Some("0000320193-25-000079"),
                    ]));
                }
            }
        }
        let distinct: std::collections::BTreeSet<&String> = keys.iter().collect();
        assert_eq!(distinct.len(), keys.len());
        assert_eq!(keys.len(), tags.len() * 6);
        assert!(
            crate::sec_facts::RESEARCH_TAGS
                .iter()
                .all(|tag| tags.contains(&("us-gaap", *tag)))
        );
    }
}
