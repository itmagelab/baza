use std::fmt;
use std::sync::Arc;

/// The final path segment of a [`crate::container::Container`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BundleName(Arc<str>);

impl Default for BundleName {
    fn default() -> Self {
        Self(Arc::from(""))
    }
}

impl BundleName {
    pub fn new(name: impl Into<String>) -> Self {
        Self(Arc::from(name.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BundleName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
