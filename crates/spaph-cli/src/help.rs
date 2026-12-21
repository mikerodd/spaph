//! Console help output, rendered from the command grammar.

use crate::grammar;

/// The short help shown by a bare `help`: the most common commands and the topic list.
pub(crate) fn print_help() -> Vec<String> {
    let mut out = Vec::new();
    out.push("spaph - Simple Portable Audio Plugins Host".to_string());
    out.push("Commands:".to_string());
    out.push(
        "  help [topic|all]              Show this help, a topic, or all commands".to_string(),
    );
    out.push("  quit | exit                   Exit the shell".to_string());
    out.push("  disconnect all|audio|midi     Tear down connections".to_string());
    out.push("  backend list                  List audio backends".to_string());
    out.push("  exec <script> [name=value...]  Run a script".to_string());
    out.push("  session save|overwrite|load   Save, replace, or load a session".to_string());
    out.push(String::new());
    out.push(format!("Topics: {}", grammar::topic_names()));
    out.push("Use 'help <topic>' for details, or 'help all' for the full list.".to_string());
    out
}

/// Render `help <topic>`, or `None` if the topic is unknown.
pub(crate) fn render_topic(name: &str) -> Option<Vec<String>> {
    grammar::topic(name).map(grammar::render)
}
