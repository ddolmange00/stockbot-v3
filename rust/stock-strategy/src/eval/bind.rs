//! Name binding — the judgment of stage 4 (`capability.rs` `check_guards`)
//! made again for the VM — and static typing, per guard and per entry.

use std::collections::BTreeMap;

use super::parser::Node;
use super::value::ValueType;
use super::{Binder, EvalContext, EvalError, Guard, Program, UndeclaredCause};
use crate::registry::capability::CapabilityId;
use crate::registry::inputs::{self, Binding};

/// Binds each identifier, in order of first appearance, through `binder`, and returns the
/// pairs in that order. The first identifier that does not bind is the refusal.
pub(super) fn bind_names<'a, D: Binder>(
    names: &[(&'a str, usize)],
    binder: &D,
) -> Result<Vec<(&'a str, D::Bound)>, EvalError> {
    let mut bound = Vec::with_capacity(names.len());
    for &(identifier, offset) in names {
        bound.push((identifier, binder.bind(identifier, offset)?));
    }
    Ok(bound)
}

/// A package guard's name ([`super::CapabilityBinder`]): through [`inputs::bind_entry`] at the
/// entry's trigger timeframe, to a capability the package declares.
pub(super) fn bind_capability(
    identifier: &str,
    offset: usize,
    ctx: &EvalContext<'_>,
) -> Result<CapabilityId, EvalError> {
    let undeclared = |cause: UndeclaredCause| EvalError::UndeclaredInput {
        identifier: identifier.to_owned(),
        offset,
        cause,
    };
    match inputs::bind_entry(identifier, Some(ctx.trigger_tf), ctx.price_tf, ctx.registry) {
        Binding::Capability(id) if ctx.declared.contains(&id) => Ok(id),
        Binding::Capability(id) => Err(undeclared(UndeclaredCause::NotDeclared(id))),
        // `bind` answers `BarWithoutTimeframe` only for a `None` timeframe,
        // and the timeframe passed here is always `Some`. Either way the
        // name reads no capability, so it is refused, never let through.
        Binding::BarWithoutTimeframe | Binding::Unbound => {
            Err(undeclared(UndeclaredCause::NoProducer))
        }
    }
}

/// What a program requires of one input, fixed at compile time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputType {
    /// This type.
    Known(ValueType),
    /// No use fixes the type: the input is only compared, with `==` / `!=`,
    /// with other inputs of the class named by its smallest slot. Every input
    /// of the class must carry the same type at evaluation.
    SameAs(usize),
}

/// The static type of a node: known, or the still-open type of an input.
#[derive(Clone, Copy)]
enum Ty {
    Known(ValueType),
    Input(usize),
}

/// Types the tree; the whole guard must be `Bool`.
///
/// Constraints are applied in post-order: a node's operands, left to right,
/// each with its own subtree, before the constraint the node places on them.
/// The use refused is the first conflicting one in that order, which is not
/// always the leftmost in the text (`close == (close > 1)` fixes `close` as
/// `NUMBER` inside the parentheses first, so the use refused is the one at
/// offset 0). The order is a fixed function of the tree, so the refusal is
/// deterministic.
pub(super) fn infer(root: &Node, input_count: usize) -> Result<Vec<InputType>, EvalError> {
    let mut typer = Typer::new(input_count);
    typer.boolean(root)?;
    Ok((0..input_count)
        .map(|slot| {
            let class = typer.class(slot);
            match typer.ty[class] {
                Some(ty) => InputType::Known(ty),
                None => InputType::SameAs(class),
            }
        })
        .collect())
}

/// Gives each input name one type across the guards of one entry: they read
/// one `EvalInput`, so a name is one slot with one type.
///
/// Guards are merged in the order given — `can_arm`, `can_trigger`,
/// `invalidate` — and within a guard input by input, in sorted order. A
/// `Known` type fixes the name's entry-wide class; a `SameAs` input joins the
/// class of its guard's representative, so inputs compared with each other in
/// any guard share one class across all of them, and a type fixed anywhere in
/// the class reaches every member. The first guard whose typing contradicts
/// what the guards before it fixed is refused, tagged with that guard:
/// `TYPE_MISMATCH` at the input's first use in the guard, `expected` = its
/// requirement there (for a joined input, the type of the class it joins),
/// `found` = the type fixed before. On success every input whose class ends up
/// typed becomes `Known` in every guard; the others keep their per-guard
/// classes.
pub(super) fn unify_entry(guards: &mut [(Guard, &mut Program)]) -> Result<(), EvalError> {
    // One entry-wide slot per distinct name, numbered in first-seen order.
    let (slots, count) = {
        let mut index: BTreeMap<&str, usize> = BTreeMap::new();
        let slots: Vec<Vec<usize>> = guards
            .iter()
            .map(|(_, program)| {
                program
                    .inputs
                    .iter()
                    .map(|name| {
                        let next = index.len();
                        *index.entry(name.as_str()).or_insert(next)
                    })
                    .collect()
            })
            .collect();
        (slots, index.len())
    };
    let mut typer = Typer::new(count);
    for ((guard, program), slots) in guards.iter().zip(&slots) {
        for (slot, ty) in program.types.iter().enumerate() {
            let offset = program.offsets[slot];
            let merged = match *ty {
                InputType::Known(expected) => typer.fix(slots[slot], expected, offset),
                InputType::SameAs(class) => typer.join(slots[class], slots[slot], offset),
            };
            merged.map_err(|error| guard.tag(error))?;
        }
    }
    for ((_, program), slots) in guards.iter_mut().zip(&slots) {
        for (slot, ty) in program.types.iter_mut().enumerate() {
            if let Some(fixed) = typer.ty[typer.class(slots[slot])] {
                *ty = InputType::Known(fixed);
            }
        }
    }
    Ok(())
}

/// Union-find over input slots. A class's representative is its smallest
/// slot, and carries the type fixed for the class so far.
struct Typer {
    parent: Vec<usize>,
    ty: Vec<Option<ValueType>>,
}

impl Typer {
    fn new(slots: usize) -> Typer {
        Typer {
            parent: (0..slots).collect(),
            ty: vec![None; slots],
        }
    }

    fn class(&self, mut slot: usize) -> usize {
        while self.parent[slot] != slot {
            slot = self.parent[slot];
        }
        slot
    }

    fn node(&mut self, node: &Node) -> Result<Ty, EvalError> {
        match node {
            Node::Literal { value, .. } => Ok(Ty::Known(value.value_type())),
            Node::Input { slot, .. } => Ok(Ty::Input(*slot)),
            Node::Not { operand, .. } => {
                self.boolean(operand)?;
                Ok(Ty::Known(ValueType::Bool))
            }
            Node::And { operands, .. } | Node::Or { operands, .. } => {
                for operand in operands {
                    self.boolean(operand)?;
                }
                Ok(Ty::Known(ValueType::Bool))
            }
            Node::Compare {
                op, left, right, ..
            } => {
                let left_ty = self.node(left)?;
                let right_ty = self.node(right)?;
                if op.is_ordering() {
                    self.require(left_ty, ValueType::Number, left.offset())?;
                    self.require(right_ty, ValueType::Number, right.offset())?;
                } else {
                    self.same(left_ty, left.offset(), right_ty, right.offset())?;
                }
                Ok(Ty::Known(ValueType::Bool))
            }
        }
    }

    fn boolean(&mut self, node: &Node) -> Result<(), EvalError> {
        let ty = self.node(node)?;
        self.require(ty, ValueType::Bool, node.offset())
    }

    /// The operand at `offset` must be `expected`.
    fn require(&mut self, ty: Ty, expected: ValueType, offset: usize) -> Result<(), EvalError> {
        match ty {
            Ty::Known(found) if found == expected => Ok(()),
            Ty::Known(found) => Err(EvalError::TypeMismatch {
                offset,
                expected,
                found,
            }),
            Ty::Input(slot) => self.fix(slot, expected, offset),
        }
    }

    /// `==` / `!=`: one type on both sides. A refusal points at the operand
    /// that disagrees with what is already known.
    fn same(
        &mut self,
        left: Ty,
        left_offset: usize,
        right: Ty,
        right_offset: usize,
    ) -> Result<(), EvalError> {
        match (left, right) {
            (Ty::Known(expected), Ty::Known(found)) if expected != found => {
                Err(EvalError::TypeMismatch {
                    offset: right_offset,
                    expected,
                    found,
                })
            }
            (Ty::Known(_), Ty::Known(_)) => Ok(()),
            (Ty::Known(expected), Ty::Input(slot)) => self.fix(slot, expected, right_offset),
            (Ty::Input(slot), Ty::Known(expected)) => self.fix(slot, expected, left_offset),
            (Ty::Input(left), Ty::Input(right)) => self.join(left, right, right_offset),
        }
    }

    /// The input use at `offset` requires `expected` of its class.
    fn fix(&mut self, slot: usize, expected: ValueType, offset: usize) -> Result<(), EvalError> {
        let class = self.class(slot);
        match self.ty[class] {
            Some(found) if found != expected => Err(EvalError::TypeMismatch {
                offset,
                expected,
                found,
            }),
            _ => {
                self.ty[class] = Some(expected);
                Ok(())
            }
        }
    }

    /// Two inputs compared with each other share one class.
    fn join(&mut self, left: usize, right: usize, offset: usize) -> Result<(), EvalError> {
        let (left, right) = (self.class(left), self.class(right));
        if left == right {
            return Ok(());
        }
        let ty = match (self.ty[left], self.ty[right]) {
            (Some(expected), Some(found)) if expected != found => {
                return Err(EvalError::TypeMismatch {
                    offset,
                    expected,
                    found,
                });
            }
            (left_ty, right_ty) => left_ty.or(right_ty),
        };
        let (keep, merged) = (left.min(right), left.max(right));
        self.parent[merged] = keep;
        self.ty[keep] = ty;
        Ok(())
    }
}
