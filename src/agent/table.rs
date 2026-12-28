//! One question for several folders: a secret for a command is one row, however many folders
//! ask for it, and each folder has a tick of its own. A yes is for the crossing of the two,
//! and what is remembered stays per folder.

use super::window::{AskingFolder, Decision, Item};
use std::path::Path;

pub(super) struct Table {
    pub items: Vec<Item>,
    /// In the order of their paths.
    pub folders: Vec<AskingFolder>,
    /// Of each question put in, its folder and its row.
    cells: Vec<(usize, usize)>,
}

impl Table {
    /// Of the folder and the item of each question, in the order the rows are to have.
    pub fn new<'a>(asked: impl Iterator<Item = (&'a Path, &'a Item)> + Clone) -> Self {
        let mut paths: Vec<&Path> = asked.clone().map(|(folder, _)| folder).collect();
        paths.sort_unstable();
        paths.dedup();
        let mut folders: Vec<AskingFolder> = paths
            .iter()
            .map(|path| AskingFolder {
                folder: path.display().to_string(),
                items: Vec::new(),
            })
            .collect();
        let mut items: Vec<Item> = Vec::new();
        let mut cells = Vec::new();
        for (path, item) in asked {
            let folder = paths.partition_point(|known| *known < path);
            let asks_for = &mut folders[folder].items;
            // Alike in all that is shown, but twice in one folder: something not shown differs,
            // such as the environment, so it stays a question of its own.
            let known =
                (0..items.len()).find(|row| items[*row] == *item && !asks_for.contains(row));
            let row = known.unwrap_or_else(|| {
                items.push(item.clone());
                items.len() - 1
            });
            asks_for.push(row);
            cells.push((folder, row));
        }
        Self {
            items,
            folders,
            cells,
        }
    }

    /// The questions, by their order at first, that the operator said yes to. An answer that
    /// says nothing of the folders is one for the only folder, or a no.
    pub fn released(&self, decision: &Decision) -> Vec<usize> {
        let in_folder = |folder: usize| match &decision.folders {
            Some(folders) => folders.contains(&folder),
            None => self.folders.len() == 1,
        };
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, (folder, row))| in_folder(*folder) && decision.released.contains(row))
            .map(|(at, _)| at)
            .collect()
    }
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
