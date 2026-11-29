use crate::{error::Error, identifier::Identifier};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub(crate) fn indexed_execution_order(
    pending: &mut [usize],
    successors: &[Vec<usize>],
) -> Vec<usize> {
    let mut ready: Vec<_> = (0..pending.len()).filter(|&i| pending[i] == 0).collect();
    let mut order = Vec::with_capacity(pending.len());
    while let Some(operator) = ready.pop() {
        order.push(operator);
        for &destination in &successors[operator] {
            pending[destination] -= 1;
            if pending[destination] == 0 {
                ready.push(destination);
            }
        }
    }
    order
}

pub(crate) fn dependency_order<'a>(
    nodes: impl Iterator<Item = &'a Identifier>,
    edges: impl Iterator<Item = (&'a Identifier, &'a Identifier)>,
    cycle_error: &'static str,
) -> Result<Vec<Identifier>, Error> {
    let nodes: Vec<_> = nodes.collect();
    let mut prerequisites = BTreeMap::<_, Vec<_>>::new();
    for (parent, child) in edges {
        prerequisites.entry(child).or_default().push(parent);
    }
    // Follow graphlib's insertion order, including prerequisites seen before their declaration.
    let mut insertion_order = Vec::with_capacity(nodes.len());
    let mut seen = BTreeSet::new();
    let mut children = BTreeMap::<_, Vec<_>>::new();
    for &node in &nodes {
        if seen.insert(node) {
            insertion_order.push(node);
        }
        for &parent in prerequisites.get(node).into_iter().flatten() {
            if seen.insert(parent) {
                insertion_order.push(parent);
            }
            children.entry(parent).or_default().push(node);
        }
    }
    let mut incoming: BTreeMap<_, _> = prerequisites
        .into_iter()
        .map(|(node, values)| (node, values.len()))
        .collect();
    let mut ready: VecDeque<_> = insertion_order
        .into_iter()
        .filter(|node| !incoming.contains_key(node))
        .collect();
    let mut ordered = Vec::with_capacity(nodes.len());
    while let Some(node) = ready.pop_front() {
        ordered.push(node.clone());
        for &child in children.get(node).into_iter().flatten() {
            let count = incoming.get_mut(child).expect("declared prerequisite");
            *count -= 1;
            if *count == 0 {
                ready.push_back(child);
            }
        }
    }
    if ordered.len() != nodes.len() {
        return Err(Error::Invalid(cycle_error.into()));
    }
    Ok(ordered)
}
