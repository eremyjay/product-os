/// A bounded size hint for HTTP bodies.
#[derive(Debug, Clone, Default)]
pub struct SizeHint {
    lower: u64,
    upper: Option<u64>,
}

impl SizeHint {
    /// Create an empty size hint (lower = 0, upper = None).
    pub fn new() -> Self {
        SizeHint::default()
    }

    /// Create a size hint with an exact value.
    pub fn with_exact(n: u64) -> Self {
        SizeHint {
            lower: n,
            upper: Some(n),
        }
    }

    /// Returns the lower bound.
    pub fn lower(&self) -> u64 {
        self.lower
    }

    /// Returns the upper bound, if known.
    pub fn upper(&self) -> Option<u64> {
        self.upper
    }

    /// Set the lower bound.
    pub fn set_lower(&mut self, val: u64) {
        self.lower = val;
    }

    /// Set the upper bound.
    pub fn set_upper(&mut self, val: u64) {
        self.upper = Some(val);
    }

    /// Returns the exact size, if lower == upper.
    pub fn exact(&self) -> Option<u64> {
        if Some(self.lower) == self.upper {
            Some(self.lower)
        } else {
            None
        }
    }
}
