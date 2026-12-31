#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Provider {
    Zip,
    /// Legacy installs predate extension ids.
    Fluffy,
    Extension(String),
    Fomod,
}

impl Provider {
    pub fn extension(&self) -> Option<&str> {
        match self {
            Self::Extension(id) => Some(id),
            Self::Fluffy => Some("fluffy"),
            _ => None,
        }
    }
}
