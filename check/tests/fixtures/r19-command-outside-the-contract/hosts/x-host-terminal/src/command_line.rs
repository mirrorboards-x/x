//! The command line, from the contracts and the program's own commands.

use clap::Command;

pub const VERSION_WORD: &str = "version";
pub const NETWORK_WORD: &str = "network";

pub fn command_line(words: &[String]) -> Command {
    let mut root = Command::new(words[0].clone());
    for word in &words[1..] {
        root = root.subcommand(Command::new(word.clone()));
    }

    root.subcommand(Command::new(VERSION_WORD))
        .subcommand(Command::new("completion"))
        .subcommand(Command::new("vault"))
        .subcommand(Command::new(NETWORK_WORD).subcommand(Command::new("add")))
}
