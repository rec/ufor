//! TX81Z and WT11 operator routing in front-panel numbering.

use crate::error::Error;

/// Current-sample modulation edges and additive output carriers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Algorithm {
    pub edges: &'static [(usize, usize)],
    pub carriers: &'static [usize],
}

/// All eight algorithms evaluate in this order.
pub const OPERATOR_ORDER: [usize; 4] = [4, 3, 2, 1];
/// The delayed feedback loop returns operator 4 to itself.
pub const FEEDBACK_OPERATOR: usize = 4;

pub fn algorithm(number: u8) -> Result<&'static Algorithm, Error> {
    if !(1..=8).contains(&number) {
        return Err(Error::Invalid(
            "TX81Z algorithm must be from 1 through 8".into(),
        ));
    }
    Ok(&ALGORITHMS[usize::from(number - 1)])
}

const ALGORITHMS: [Algorithm; 8] = [
    Algorithm {
        edges: &[(4, 3), (3, 2), (2, 1)],
        carriers: &[1],
    },
    Algorithm {
        edges: &[(4, 2), (3, 2), (2, 1)],
        carriers: &[1],
    },
    Algorithm {
        edges: &[(3, 2), (4, 1), (2, 1)],
        carriers: &[1],
    },
    Algorithm {
        edges: &[(4, 3), (3, 1), (2, 1)],
        carriers: &[1],
    },
    Algorithm {
        edges: &[(4, 3), (2, 1)],
        carriers: &[1, 3],
    },
    Algorithm {
        edges: &[(4, 3), (4, 2), (4, 1)],
        carriers: &[1, 2, 3],
    },
    Algorithm {
        edges: &[(4, 3)],
        carriers: &[1, 2, 3],
    },
    Algorithm {
        edges: &[],
        carriers: &[1, 2, 3, 4],
    },
];
