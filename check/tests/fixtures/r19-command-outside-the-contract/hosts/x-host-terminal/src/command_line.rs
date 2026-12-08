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
        .subcommand(Command::new("vault"))
        .subcommand(Command::new(NETWORK_WORD).subcommand(Command::new("add")))
}

/// A written word turned into a `String`.
pub fn debug_command(root: Command) -> Command {
    root.subcommand(Command::new("debug".to_owned()))
}

/// Commands inside a macro call.
pub fn plugin_commands() -> Vec<Command> {
    vec![Command::new("plugin"), Command::new(String::from("doctor"))]
}

/// A word this tool cannot read.
pub fn named_command(name: &str) -> Command {
    Command::new(name)
}
