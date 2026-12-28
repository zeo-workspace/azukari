//! What the questions say, in each language. The windows speak the desktop's; the terminal
//! interface and an application that shows the questions get English.
//!
//! Names come from the operator and from programs: whoever shows these sentences escapes them.

use super::language::Language::{self, English, Portuguese};
use super::warning::Why;
use super::window::{Edits, Item, Jailed, PasswordFor, Question, Removed};
use crate::check::escape as visible;
use crate::secret::{Difference, Field, Policy};
use serde_json::{Value, json};

/// The confirmation of a change.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Texts {
    pub title: String,
    pub lines: Vec<String>,
    /// The word on the button.
    pub action: String,
}

/// What the windows say besides the question itself. `%1` is a number they fill in.
pub fn fixed(language: Language) -> Value {
    let pick = |english, portuguese| language.pick(english, portuguese);
    json!({
        "lasts": pick("Release for", "Liberar por"),
        "session": pick("this session", "esta sessão"),
        "once": pick("once", "uma vez"),
        "hour": pick("1 hour", "1 hora"),
        "denied": pick("Denied in %1 s without an answer", "Negado em %1 s sem resposta"),
        "cancelled": pick("Cancelled in %1 s without an answer", "Cancelado em %1 s sem resposta"),
        "deny": pick("Deny", "Negar"),
        "cancel": pick("Cancel", "Cancelar"),
        "release": pick("Release", "Liberar"),
        "release_some": pick("Release %1", "Liberar %1"),
        "folders": pick("Folders", "Pastas"),
        "secrets": pick("Secrets", "Segredos"),
    })
}

pub fn asks(program: &str, question: &Question, language: Language) -> String {
    let asks = match (language, question.items.len()) {
        (English, 1) => format!("{program} asks for a secret"),
        (English, count) => format!("{program} asks for {count} secrets"),
        (Portuguese, 1) => format!("{program} pede um segredo"),
        (Portuguese, count) => format!("{program} pede {count} segredos"),
    };
    match (language, question.folders.len()) {
        (_, 0) => asks,
        (English, count) => format!("{asks} in {count} folders"),
        (Portuguese, count) => format!("{asks} em {count} pastas"),
    }
}

/// Which folders a secret is for, when it is not for all of the ones in the question.
pub fn only_in(question: &Question, item: usize, language: Language) -> String {
    let folders = question.only_in(item).join(", ");
    match language {
        _ if folders.is_empty() => String::new(),
        English => format!("Only in {folders}"),
        Portuguese => format!("Só em {folders}"),
    }
}

pub fn asked_by(program: &str, language: Language) -> String {
    match language {
        English => format!("Asked by {program}"),
        Portuguese => format!("Pedido por {program}"),
    }
}

/// What will be remembered of the answer, when it is not simply the session.
pub fn note(policy: Policy, folders: usize, language: Language) -> &'static str {
    match policy {
        Policy::Session => "",
        Policy::Project if folders > 1 => language.pick(
            "Remembered for each ticked folder and this command",
            "Lembrado para cada pasta marcada e este comando",
        ),
        Policy::Project => language.pick(
            "Remembered for this folder and command",
            "Lembrado para esta pasta e este comando",
        ),
        Policy::Each => language.pick("Asked every time", "Perguntado toda vez"),
        Policy::EachPassword => language.pick(
            "Asked every time, with the password",
            "Perguntado toda vez, com a senha",
        ),
    }
}

/// What leaving it out means. Shown on a row that is not ticked.
pub fn without(item: &Item, language: Language) -> &'static str {
    match item.starts_without {
        None => "",
        Some(true) => language.pick(
            "Starts without it, if it gets another one",
            "Inicia sem ele, se receber outro",
        ),
        Some(false) => language.pick("Does not start without it", "Não inicia sem ele"),
    }
}

pub fn jail(jailed: &Jailed, language: Language) -> String {
    let jail = &jailed.jail;
    let hosts = jailed.hosts.join(", ");
    match (language, hosts.is_empty()) {
        (English, true) => format!("In the jail {jail}"),
        (English, false) => {
            format!("In the jail {jail}, which keeps the value and sends it to {hosts}")
        }
        (Portuguese, true) => format!("No jail {jail}"),
        (Portuguese, false) => format!("No jail {jail}, que retém o valor e o envia a {hosts}"),
    }
}

/// How many options the jail has.
pub fn options(jailed: &Jailed, language: Language) -> String {
    match (language, jailed.options.len()) {
        (English, 1) => "1 option of the jail".to_owned(),
        (English, count) => format!("{count} options of the jail"),
        (Portuguese, 1) => "1 opção do jail".to_owned(),
        (Portuguese, count) => format!("{count} opções do jail"),
    }
}

pub fn warning(why: &Why, language: Language) -> String {
    match (language, why) {
        (English, Why::OtherFolder { place }) => {
            format!("It is kept for {place}, and this command runs in another folder")
        }
        (Portuguese, Why::OtherFolder { place }) => {
            format!("É guardado para {place}, e este comando roda em outra pasta")
        }
        (English, Why::OtherHosts { hosts, own }) => format!(
            "It would be sent to {}, which is not among its hosts ({})",
            hosts.join(", "),
            own.join(", ")
        ),
        (Portuguese, Why::OtherHosts { hosts, own }) => format!(
            "Seria enviado para {}, que não está entre os hosts dele ({})",
            hosts.join(", "),
            own.join(", ")
        ),
        (English, Why::NoVersion { package }) => format!(
            "{package} has no exact version: this would also approve whatever is published next"
        ),
        (Portuguese, Why::NoVersion { package }) => format!(
            "{package} está sem versão exata: isto aprovaria também o que for publicado depois"
        ),
        (English, Why::OtherCode { variables }) => {
            format!(
                "{} can make this command run other code",
                variables.join(", ")
            )
        }
        (Portuguese, Why::OtherCode { variables }) => format!(
            "{} pode fazer este comando executar outro código",
            variables.join(", ")
        ),
    }
}

pub fn removal(removed: &Removed, language: Language) -> Texts {
    let Removed { name, place, .. } = removed;
    let mut lines = vec![removed.reference.clone()];
    if !removed.about.is_empty() {
        lines.insert(0, removed.about.clone());
    }
    let (title, action) = match language {
        English => {
            lines.push(format!("Safe: {place}"));
            lines.push(
                "Whatever refers to it stops working. It stays in the safe's recycle bin until \
                 you empty that in KeePassXC."
                    .to_owned(),
            );
            (format!("Remove {name}?"), "Remove")
        }
        Portuguese => {
            lines.push(format!("Cofre: {place}"));
            lines.push(
                "O que usa a referência para de funcionar. O segredo fica na lixeira do cofre \
                 até você a esvaziar no KeePassXC."
                    .to_owned(),
            );
            (format!("Remover {name}?"), "Remover")
        }
    };
    Texts {
        title,
        lines,
        action: action.to_owned(),
    }
}

pub fn edit(Edits { name, fields }: &Edits, language: Language) -> Texts {
    let (title, action) = match language {
        English => (format!("Change {name}?"), "Change"),
        Portuguese => (format!("Mudar {name}?"), "Mudar"),
    };
    Texts {
        title,
        lines: fields.iter().map(|one| change(one, language)).collect(),
        action: action.to_owned(),
    }
}

fn change(change: &Difference, language: Language) -> String {
    let pick = |english, portuguese| language.pick(english, portuguese);
    let field = match change.field {
        Field::Policy => pick("Asked for", "Perguntado"),
        Field::Hosts => "Hosts",
        Field::Expires => pick("Expires", "Vence"),
        Field::Variable => pick("Variable", "Variável"),
        Field::Name => pick("Name", "Nome"),
        Field::Service => pick("Service", "Serviço"),
        Field::Site => "Site",
        Field::Note => pick("Note", "Nota"),
        Field::Safe => pick("Safe", "Cofre"),
    };
    let shown = |text: &str| match (change.field, text) {
        (Field::Expires, "") => pick("never", "nunca").to_owned(),
        (_, "") => "—".to_owned(),
        (Field::Policy, word) if language == Portuguese => match Policy::parse(word) {
            Some(Policy::Project) => "uma vez por projeto".to_owned(),
            Some(Policy::Session) => "uma vez por sessão".to_owned(),
            Some(Policy::Each) => "todas as vezes".to_owned(),
            Some(Policy::EachPassword) => "todas as vezes, com a senha".to_owned(),
            None => word.to_owned(),
        },
        (_, text) => text.to_owned(),
    };
    format!("{field}: {} → {}", shown(&change.old), shown(&change.new))
}

/// The password window. Its names are escaped here.
#[derive(Debug)]
pub struct Password {
    pub title: &'static str,
    pub text: String,
    /// The word beside the field.
    pub prompt: &'static str,
    /// Whether to type it twice.
    pub repeat: bool,
}

/// How many characters fit in a line of the password window. It breaks none by itself: with
/// nine folders in one line it was as wide as the screen, and cut them.
const ACROSS: usize = 80;

/// `label: one, two`, going on in the next line where the next one would pass `across`.
fn listed(label: &str, parts: impl Iterator<Item = String>, across: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = format!("{label}: ");
    for (at, part) in parts.enumerate() {
        if at > 0 && line.chars().count() + part.chars().count() < across {
            line.push_str(", ");
        } else if at > 0 {
            lines.push(format!("{line},"));
            line = String::from("    ");
        }
        line.push_str(&part);
    }
    lines.push(line);
    lines
}

pub fn password(what: &PasswordFor, language: Language) -> Password {
    let pick = |english, portuguese| language.pick(english, portuguese);
    let (title, text) = match what {
        PasswordFor::Create => (
            pick("New safe", "Novo cofre"),
            pick(
                "Choose the password of azukari's new safe.\nNobody can recover it for you: \
                 keep a copy with your other important passwords.",
                "Escolha a senha do novo cofre do azukari.\nNinguém consegue recuperá-la para \
                 você: guarde uma cópia com as suas outras senhas importantes.",
            )
            .to_owned(),
        ),
        PasswordFor::Open {
            wrong,
            folders,
            names,
            new_projects,
            attaches,
        } => {
            let mut lines = vec![first_line(*wrong, language)];
            if !names.is_empty() {
                let names = names.iter().map(|name| visible(name));
                lines.extend(listed(pick("For", "Para"), names, ACROSS));
            }
            for folder in new_projects {
                let folder = visible(&folder.display().to_string());
                let to = pick(
                    "To make the safe of a new project",
                    "Para criar o cofre de um projeto novo",
                );
                lines.push(format!("{to}: {folder}"));
            }
            if new_projects.is_empty() && !folders.is_empty() {
                let folders = folders
                    .iter()
                    .map(|folder| visible(&folder.display().to_string()));
                // A line for each: paths side by side are hard to tell apart.
                lines.extend(listed(pick("In", "Em"), folders, 0));
            }
            if let Some(program) = attaches {
                lines.push(attached(program, language));
            }
            (pick("Open the safe", "Abrir o cofre"), lines.join("\n"))
        }
        PasswordFor::Release { names } => {
            let names = visible(&names.join(pick(" and ", " e ")));
            let text = match language {
                English => format!("The safe's password, to release {names}."),
                Portuguese => format!("A senha do cofre, para liberar {names}."),
            };
            (pick("Confirm", "Confirmar"), text)
        }
        PasswordFor::Attach { program, wrong } => (
            pick("Let an application ask", "Deixar um aplicativo perguntar"),
            format!(
                "{}\n{}",
                first_line(*wrong, language),
                attached(program, language)
            ),
        ),
        PasswordFor::NewValue { name } => {
            let name = visible(name);
            let text = match language {
                English => format!("The value to keep as {name}."),
                Portuguese => format!("O valor a guardar como {name}."),
            };
            (pick("New value", "Novo valor"), text)
        }
    };
    let prompt = if matches!(what, PasswordFor::NewValue { .. }) {
        pick("Value:", "Valor:")
    } else {
        pick("Password:", "Senha:")
    };
    Password {
        title,
        text,
        prompt,
        repeat: *what == PasswordFor::Create,
    }
}

fn first_line(wrong: Option<u8>, language: Language) -> String {
    match (language, wrong) {
        (English, None) => "Password of azukari's safe.".to_owned(),
        (English, Some(left)) => format!("Wrong password. Tries left: {left}."),
        (Portuguese, None) => "Senha do cofre do azukari.".to_owned(),
        (Portuguese, Some(left)) => format!("Senha errada. Tentativas restantes: {left}."),
    }
}

/// What the password lets an application do.
fn attached(program: &str, language: Language) -> String {
    let program = visible(program);
    match language {
        English => format!(
            "From now on {program} itself asks you before a command it starts gets a secret, \
             and passes on your answer. Until {program} is closed."
        ),
        Portuguese => format!(
            "A partir de agora é o próprio {program} que pergunta antes de um comando iniciado \
             por ele receber um segredo, e repassa a sua resposta. Até {program} ser fechado."
        ),
    }
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
