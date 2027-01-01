use std::fmt;
use std::sync::Arc;

/// A validated box name used as a path segment inside a [`crate::container::Container`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BoxName(Arc<str>);

impl BoxName {
    pub fn new(name: impl Into<String>) -> Self {
        Self(Arc::from(name.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BoxName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
