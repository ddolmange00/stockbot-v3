//! The order columns are made in: a column after the columns it reads (`ColumnSpec::reads`), each
//! once — the dependency graph of the feature layer's catalogue.

use std::collections::BTreeSet;

use crate::catalogue::ColumnSpec;
use crate::supply::FeatureError;

/// The columns `names` need from `table`, every column after the ones it reads, each once:
/// `names` and what they read, transitively. A name not in the table or a cycle refuses.
pub fn plan<'a>(
    table: &'a [ColumnSpec],
    names: &[&str],
) -> Result<Vec<&'a ColumnSpec>, FeatureError> {
    let mut out: Vec<&'a ColumnSpec> = Vec::new();
    let mut done: BTreeSet<&str> = BTreeSet::new();
    for name in names {
        visit(table, name, &mut Vec::new(), &mut done, &mut out)?;
    }
    Ok(out)
}

fn visit<'a>(
    table: &'a [ColumnSpec],
    name: &str,
    path: &mut Vec<&'a str>,
    done: &mut BTreeSet<&'a str>,
    out: &mut Vec<&'a ColumnSpec>,
) -> Result<(), FeatureError> {
    let spec = table
        .iter()
        .find(|spec| spec.name == name)
        .ok_or_else(|| FeatureError::UnknownColumn(name.to_owned()))?;
    if done.contains(spec.name) {
        return Ok(());
    }
    if path.contains(&spec.name) {
        return Err(FeatureError::Cycle(spec.name.to_owned()));
    }
    path.push(spec.name);
    for read in spec.reads {
        visit(table, read, path, done, out)?;
    }
    path.pop();
    done.insert(spec.name);
    out.push(spec);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::{CATALOGUE, ColumnKind, ColumnSpec, Provision};

    fn names(specs: &[&ColumnSpec]) -> Vec<&'static str> {
        specs.iter().map(|spec| spec.name).collect()
    }

    #[test]
    fn a_column_comes_after_what_it_reads_and_once() {
        let order = plan(
            CATALOGUE,
            &["ext_low_present", "ext_low_session", "atr_14_at_entry"],
        )
        .expect("plan");
        assert_eq!(
            names(&order),
            [
                "ext_low_session",
                "ext_low_present",
                "atr_14",
                "atr_14_at_entry"
            ]
        );
    }

    #[test]
    fn an_unknown_name_or_a_cycle_refuses() {
        assert!(matches!(
            plan(CATALOGUE, &["no_such_column"]),
            Err(FeatureError::UnknownColumn(name)) if name == "no_such_column"
        ));
        let spec = |name: &'static str, reads: &'static [&'static str]| ColumnSpec {
            name,
            kind: ColumnKind::Bool,
            provision: Provision::Value,
            input: "test",
            reads,
            meaning: "test",
        };
        let table = [spec("a", &["b"]), spec("b", &["a"])];
        assert!(matches!(plan(&table, &["a"]), Err(FeatureError::Cycle(_))));
    }
}
