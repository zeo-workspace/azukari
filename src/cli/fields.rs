//! The options that say what a secret is and where it is kept, shared by `add`, `edit` and
//! `import`.

use super::{Args, UsageError, Where, flag};
use crate::secret::{Changes, Day, Policy, hosts};
use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Default)]
pub struct Fields {
    pub changes: Changes,
    pub home: Option<Where>,
}

impl Fields {
    /// Takes the option `name`, or says that it is not one.
    pub fn take(
        &mut self,
        name: &str,
        at: usize,
        inline: Option<String>,
        args: &mut Args<impl Iterator<Item = OsString>>,
    ) -> Result<(), UsageError> {
        let option = match name {
            "--project" | "--shared" => return self.place(name, at, inline, args),
            "--variable" => "--variable",
            "--name" => "--name",
            "--service" => "--service",
            "--site" => "--site",
            "--note" => "--note",
            "--hosts" => "--hosts",
            "--expires" => "--expires",
            "--policy" => "--policy",
            _ => return Err(UsageError::UnknownOption { arg: at }),
        };
        let bad = |reason| UsageError::BadSetting {
            name: option,
            reason,
        };
        let (_, value) = args.value(option, at, inline)?;
        let text = value.into_string().map_err(|_| bad("not UTF-8"))?;
        let changes = &mut self.changes;
        match option {
            "--variable" => changes.variable = Some(text),
            "--name" => changes.name = Some(text),
            "--service" => changes.service = Some(text),
            "--site" => changes.site = Some(text),
            "--note" => changes.note = Some(text),
            "--hosts" => changes.hosts = Some(hosts(&text)),
            "--expires" if text == "never" => changes.expires = Some(None),
            "--expires" => {
                let day = Day::parse(&text);
                changes.expires =
                    Some(Some(day.ok_or_else(|| {
                        bad("expected a date like 2027-01-31, or never")
                    })?));
            }
            _ => {
                changes.policy = Some(
                    Policy::parse(&text)
                        .ok_or_else(|| bad("expected project, session, each or each+password"))?,
                );
            }
        }
        Ok(())
    }

    pub fn place(
        &mut self,
        name: &str,
        at: usize,
        inline: Option<String>,
        args: &mut Args<impl Iterator<Item = OsString>>,
    ) -> Result<(), UsageError> {
        if self.home.is_some() {
            return Err(UsageError::DuplicateName { arg: at });
        }
        self.home = Some(if name == "--shared" {
            flag(at, inline.as_ref())?;
            Where::Shared
        } else {
            Where::Project(PathBuf::from(args.value("--project", at, inline)?.1))
        });
        Ok(())
    }
}
