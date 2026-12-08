//! The command line, from the contracts and the program's own commands.

use clap::Command;

pub const VERSION_WORD: &str = "version";
pub const NETWORK_WORD: &str = "network";

/// A word of the tree the contracts give.
pub struct Node {
    pub word: String,
    pub children: Vec<Node>,
}

/// The commands of the contracts, one per node.
pub fn command_of(node: &Node) -> Command {
    let mut command = Command::new(node.word.clone());
    for child in &node.children {
        command = command.subcommand(command_of(child));
    }

    command
}

pub fn command_line(root: &Node) -> Command {
    command_of(root)
        .subcommand(Command::new(VERSION_WORD))
        .subcommand(Command::new("completion"))
        .subcommand(Command::new(NETWORK_WORD).subcommand(Command::new("list")))
}
