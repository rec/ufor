//! DX7 operator routing in front-panel numbering.

use crate::{error::Error, graph::indexed_execution_order};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Algorithm {
    edges: &'static [(usize, usize)],
    carriers: &'static [usize],
    feedback: (usize, usize),
}

impl Algorithm {
    pub fn edges(&self) -> &'static [(usize, usize)] {
        self.edges
    }

    pub fn carriers(&self) -> &'static [usize] {
        self.carriers
    }

    pub fn feedback(&self) -> (usize, usize) {
        self.feedback
    }

    /// Current-sample evaluation order, in front-panel numbering.
    pub fn operator_order(&self) -> [usize; 6] {
        let mut pending = [0; 6];
        let mut successors = std::array::from_fn::<_, 6, _>(|_| Vec::new());
        for &(source, destination) in self.edges {
            pending[destination - 1] += 1;
            successors[source - 1].push(destination - 1);
        }
        let order = indexed_execution_order(&mut pending, &successors);
        let order: [usize; 6] = order.try_into().expect("DX7 algorithm is acyclic");
        order.map(|index| index + 1)
    }

    const fn new(
        edges: &'static [(usize, usize)],
        carriers: &'static [usize],
        feedback: (usize, usize),
    ) -> Self {
        Self {
            edges,
            carriers,
            feedback,
        }
    }
}

pub fn algorithm(number: u8) -> Result<&'static Algorithm, Error> {
    if !(1..=32).contains(&number) {
        return Err(Error::Invalid(
            "DX7 algorithm must be from 1 through 32".into(),
        ));
    }
    Ok(&ALGORITHMS[usize::from(number - 1)])
}

const ALGORITHMS: [Algorithm; 32] = [
    Algorithm::new(&[(2, 1), (6, 5), (5, 4), (4, 3)], &[1, 3], (6, 6)),
    Algorithm::new(&[(2, 1), (6, 5), (5, 4), (4, 3)], &[1, 3], (2, 2)),
    Algorithm::new(&[(3, 2), (2, 1), (6, 5), (5, 4)], &[1, 4], (6, 6)),
    Algorithm::new(&[(3, 2), (2, 1), (6, 5), (5, 4)], &[1, 4], (4, 6)),
    Algorithm::new(&[(2, 1), (4, 3), (6, 5)], &[1, 3, 5], (6, 6)),
    Algorithm::new(&[(2, 1), (4, 3), (6, 5)], &[1, 3, 5], (5, 6)),
    Algorithm::new(&[(2, 1), (4, 3), (6, 5), (5, 3)], &[1, 3], (6, 6)),
    Algorithm::new(&[(2, 1), (4, 3), (6, 5), (5, 3)], &[1, 3], (4, 4)),
    Algorithm::new(&[(2, 1), (4, 3), (6, 5), (5, 3)], &[1, 3], (2, 2)),
    Algorithm::new(&[(5, 4), (6, 4), (3, 2), (2, 1)], &[1, 4], (3, 3)),
    Algorithm::new(&[(5, 4), (6, 4), (3, 2), (2, 1)], &[1, 4], (6, 6)),
    Algorithm::new(&[(4, 3), (5, 3), (6, 3), (2, 1)], &[1, 3], (2, 2)),
    Algorithm::new(&[(4, 3), (5, 3), (6, 3), (2, 1)], &[1, 3], (6, 6)),
    Algorithm::new(&[(2, 1), (5, 4), (6, 4), (4, 3)], &[1, 3], (6, 6)),
    Algorithm::new(&[(2, 1), (5, 4), (6, 4), (4, 3)], &[1, 3], (2, 2)),
    Algorithm::new(&[(2, 1), (4, 3), (6, 5), (3, 1), (5, 1)], &[1], (6, 6)),
    Algorithm::new(&[(2, 1), (4, 3), (6, 5), (3, 1), (5, 1)], &[1], (2, 2)),
    Algorithm::new(&[(2, 1), (3, 1), (6, 5), (5, 4), (4, 1)], &[1], (3, 3)),
    Algorithm::new(&[(3, 2), (2, 1), (6, 4), (6, 5)], &[1, 4, 5], (6, 6)),
    Algorithm::new(&[(3, 1), (3, 2), (5, 4), (6, 4)], &[1, 2, 4], (3, 3)),
    Algorithm::new(&[(3, 1), (3, 2), (6, 4), (6, 5)], &[1, 2, 4, 5], (3, 3)),
    Algorithm::new(&[(2, 1), (6, 3), (6, 4), (6, 5)], &[1, 3, 4, 5], (6, 6)),
    Algorithm::new(&[(3, 2), (6, 4), (6, 5)], &[1, 2, 4, 5], (6, 6)),
    Algorithm::new(&[(6, 3), (6, 4), (6, 5)], &[1, 2, 3, 4, 5], (6, 6)),
    Algorithm::new(&[(6, 4), (6, 5)], &[1, 2, 3, 4, 5], (6, 6)),
    Algorithm::new(&[(3, 2), (5, 4), (6, 4)], &[1, 2, 4], (6, 6)),
    Algorithm::new(&[(3, 2), (5, 4), (6, 4)], &[1, 2, 4], (3, 3)),
    Algorithm::new(&[(2, 1), (5, 4), (4, 3)], &[1, 3, 6], (5, 5)),
    Algorithm::new(&[(4, 3), (6, 5)], &[1, 2, 3, 5], (6, 6)),
    Algorithm::new(&[(5, 4), (4, 3)], &[1, 2, 3, 6], (5, 5)),
    Algorithm::new(&[(6, 5)], &[1, 2, 3, 4, 5], (6, 6)),
    Algorithm::new(&[], &[1, 2, 3, 4, 5, 6], (6, 6)),
];
