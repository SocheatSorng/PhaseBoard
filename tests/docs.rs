//! Docs-drift test: the commands, port and files named in the README must exist in the code.

use std::path::Path;

use phaseboard::cli::COMMANDS;
use phaseboard::db::DB_ENV;
use phaseboard::mcp::tool_names;
use phaseboard::net::DEFAULT_PORT;
use phaseboard::web::ROUTES;

fn readme() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md"))
        .unwrap_or_default()
}

#[test]
fn readme_commands_match_cli() {
    let readme = readme();
    let documented: Vec<&str> = readme
        .split('`')
        .filter_map(|s| s.strip_prefix("phaseboard "))
        .collect();
    assert!(!documented.is_empty(), "README documents no commands");
    for cmd in &documented {
        assert!(
            COMMANDS.iter().any(|(name, _)| name == cmd),
            "README documents `phaseboard {cmd}`, which the CLI does not have"
        );
    }
    for (name, _) in COMMANDS {
        assert!(
            documented.contains(name),
            "CLI command `{name}` is missing from the README"
        );
    }
}

#[test]
fn readme_port_matches_code() {
    assert!(readme().contains(&format!("127.0.0.1:{DEFAULT_PORT}")));
}

#[test]
fn repo_files_named_in_readme_exist() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let readme = readme();
    let files: Vec<&str> = readme
        .split('`')
        .filter(|s| !s.contains(char::is_whitespace) && !s.contains('\\'))
        .filter(|s| {
            *s == "LICENSE"
                || [".ps1", ".toml", ".yaml", ".md"]
                    .iter()
                    .any(|ext| s.ends_with(ext))
        })
        .collect();
    assert!(files.contains(&"build.ps1"), "README must name build.ps1");
    for file in files {
        assert!(
            root.join(file).exists(),
            "README names `{file}`, which is missing"
        );
    }
}

#[test]
fn readme_names_the_db_override_variable() {
    assert!(readme().contains(&format!("`{DB_ENV}`")));
}

#[test]
fn readme_tool_table_matches_mcp_tools() {
    let readme = readme();
    let mut documented: Vec<String> = readme
        .lines()
        .filter_map(|l| l.strip_prefix("| `"))
        .filter_map(|l| l.split_once('`').map(|(name, _)| name.to_string()))
        .filter(|name| name.contains('_'))
        .collect();
    documented.sort();
    let mut tools = tool_names();
    tools.sort();
    assert_eq!(documented, tools, "README tool table and MCP tools differ");
}

#[test]
fn readme_page_table_matches_routes() {
    let readme = readme();
    let documented: Vec<(String, String, String)> = readme
        .lines()
        .filter_map(|l| l.strip_prefix("| `/"))
        .filter_map(|l| {
            let (path, rest) = l.split_once('`')?;
            let cells: Vec<&str> = rest
                .trim()
                .trim_start_matches('|')
                .trim_end_matches('|')
                .split(" | ")
                .map(str::trim)
                .collect();
            let [methods, about] = cells.as_slice() else {
                panic!("README page row for /{path} needs a Methods and a What column");
            };
            Some((
                format!("/{path}"),
                (*methods).to_string(),
                (*about).to_string(),
            ))
        })
        .collect();
    let routes: Vec<(String, String, String)> = ROUTES
        .iter()
        .map(|(p, m, a)| ((*p).to_string(), (*m).to_string(), (*a).to_string()))
        .collect();
    assert_eq!(
        documented, routes,
        "README page table and web::ROUTES differ"
    );
}

/// Every `<kbd>` key, in order, in `text`.
fn kbd_keys(text: &str) -> Vec<String> {
    text.split("<kbd>")
        .skip(1)
        .filter_map(|s| s.split_once("</kbd>").map(|(k, _)| k.to_string()))
        .collect()
}

#[test]
fn readme_shortcuts_match_the_shortcut_list() {
    let base =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("templates/base.html"))
            .unwrap();
    let dialog = &base[base.find("<dialog id=\"shortcuts\"").unwrap()..];
    let readme = readme();
    let section = readme
        .split("### Keyboard shortcuts")
        .nth(1)
        .and_then(|s| s.split("\n#").next())
        .expect("README has a Keyboard shortcuts section");
    assert_eq!(kbd_keys(section), kbd_keys(dialog));
    assert!(kbd_keys(dialog).len() >= 5);
}
