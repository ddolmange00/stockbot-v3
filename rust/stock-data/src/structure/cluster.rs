//! Single greedy level-cluster primitive — the Rust port of
//! `stockbot/structure/cluster.py`.
//!
//! One rule, shared by every consumer: adjacent levels belong to one zone when
//! they are within `tol` **of the cluster's first (lowest) value**. Anchoring on
//! the first value rather than the running maximum is what stops transitive
//! drift — with a running anchor, `A~B` and `B~C` inside `tol` chain into one
//! zone wider than `2*tol` even though `A~C` is not, which inflates the count and
//! breaks the "one price area" intent. First-value anchoring guarantees every
//! zone spans at most `tol`.
//!
//! The projection (count vs weighted strength) stays with the consumer, as does
//! the sort: the input is **assumed already ascending by the cluster key**.

/// Clusters an ascending level sequence, first-value greedy.
///
/// `key` extracts each item's numeric coordinate. Empty input yields an empty
/// vector; the input is never mutated and every item lands in exactly one
/// cluster, in input order.
///
/// `tol` is used exactly as given — narrowing a degenerate tolerance to zero is
/// the consumer's judgement, not this primitive's. A NaN `tol` or key makes every
/// comparison false, so each item becomes its own cluster; that is the Python
/// behaviour too, and it is visible rather than silently merged.
pub fn cluster_levels<T, K>(values: &[T], tol: f64, key: K) -> Vec<Vec<T>>
where
    T: Clone,
    K: Fn(&T) -> f64,
{
    let Some((first, rest)) = values.split_first() else {
        return Vec::new();
    };
    let mut clusters: Vec<Vec<T>> = Vec::new();
    let mut current: Vec<T> = vec![first.clone()];
    let mut anchor = key(first);

    for item in rest {
        if key(item) - anchor <= tol {
            current.push(item.clone());
        } else {
            clusters.push(current);
            anchor = key(item);
            current = vec![item.clone()];
        }
    }
    clusters.push(current);
    clusters
}
