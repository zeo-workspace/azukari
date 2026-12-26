//! A reason to look twice before releasing a secret: in words, and as what it is, so that an
//! application that shows the question (`attach`) can say it in its operator's language.

use super::language::Language;
use super::words::warning;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Warning {
    pub text: String,
    #[serde(flatten)]
    pub why: Why,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "why")]
pub enum Why {
    OtherFolder {
        place: String,
    },
    OtherHosts {
        hosts: Vec<String>,
        own: Vec<String>,
    },
    NoVersion {
        package: String,
    },
    OtherCode {
        variables: Vec<String>,
    },
}

impl From<Why> for Warning {
    fn from(why: Why) -> Self {
        let text = warning(&why, Language::English);
        Self { text, why }
    }
}
