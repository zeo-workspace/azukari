//! A reason to look twice before releasing a secret: in words, and as what it is, so that an
//! application that shows the question (`attach`) can say it in its operator's language.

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
        let text = match &why {
            Why::OtherFolder { place } => {
                format!("It is kept for {place}, and this command runs in another folder")
            }
            Why::OtherHosts { hosts, own } => format!(
                "It would be sent to {}, which is not among its hosts ({})",
                hosts.join(", "),
                own.join(", ")
            ),
            Why::NoVersion { package } => format!(
                "{package} has no exact version: this would also approve whatever is \
                 published next"
            ),
            Why::OtherCode { variables } => {
                format!(
                    "{} can make this command run other code",
                    variables.join(", ")
                )
            }
        };
        Self { text, why }
    }
}
