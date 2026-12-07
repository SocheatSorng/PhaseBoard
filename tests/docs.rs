//! Docs-drift test: the commands, port and files named in the README must exist in the code.

use std::path::Path;

use phaseboard::cli::COMMANDS;
use phaseboard::net::DEFAULT_PORT;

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
