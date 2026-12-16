use std::ffi::OsStr;
use std::path::Path;

#[test]
fn rusqlite_keeps_sqlite_bundled() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("Cargo.toml must be readable");
    let manifest: toml::Value = toml::from_str(&manifest).expect("Cargo.toml must be valid TOML");
    let features = manifest["dependencies"]["rusqlite"]["features"]
        .as_array()
        .expect("rusqlite must list its enabled features");

    assert!(
        features
            .iter()
            .any(|feature| feature.as_str() == Some("bundled")),
        "rusqlite must keep its bundled feature"
    );
}

#[test]
fn rust_version_matches_pinned_toolchain() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("Cargo.toml must be readable");
    let manifest: toml::Value = toml::from_str(&manifest).expect("Cargo.toml must be valid TOML");
    let rust_version = manifest["package"]["rust-version"]
        .as_str()
        .expect("package.rust-version must be set in Cargo.toml");

    let toolchain =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/rust-toolchain.toml"))
            .expect("rust-toolchain.toml must be readable");
    let toolchain: toml::Value =
        toml::from_str(&toolchain).expect("rust-toolchain.toml must be valid TOML");
    let channel = toolchain["toolchain"]["channel"]
        .as_str()
        .expect("toolchain.channel must be set in rust-toolchain.toml");

    let matches = channel == rust_version
        || channel
            .strip_prefix(rust_version)
            .is_some_and(|rest| rest.starts_with('.'));
    assert!(
        matches,
        "Cargo.toml rust-version ({rust_version}) must match rust-toolchain.toml channel ({channel})"
    );
}

#[test]
fn report_sections_do_not_import_from_each_other() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cache_report");
    let mod_rs = std::fs::read_to_string(dir.join("mod.rs")).expect("mod.rs must be readable");
    let sections = section_modules(&mod_rs);
    assert!(
        !sections.is_empty(),
        "src/cache_report/mod.rs must declare the section modules with `mod name;`"
    );

    let mut violations = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("src/cache_report must be readable") {
        let path = entry
            .expect("src/cache_report entry must be readable")
            .path();
        let is_section_file = path.extension() == Some(OsStr::new("rs"))
            && path.file_name() != Some(OsStr::new("mod.rs"));
        if !is_section_file {
            continue;
        }
        let source = std::fs::read_to_string(&path).expect("report module must be readable");
        for section in imported_sections(&source, &sections) {
            let file = path.file_name().expect("report module has a name");
            violations.push(format!("{} imports {section}", file.to_string_lossy()));
        }
    }

    assert!(
        violations.is_empty(),
        "report sections must not import from each other: put what two of them need in \
         figures.rs, columns.rs, or session_groups.rs:\n{}",
        violations.join("\n")
    );
}

#[test]
fn section_modules_are_the_declared_modules_that_sections_do_not_share() {
    let mod_rs = "mod by_model;\npub mod by_step;\npub(crate) mod by_session;\nmod by_gap; // note\n\
                  mod columns;\nmod figures;\nmod session_groups;\nmod steps;\n\
                  use crate::db;\n#[cfg(test)]\nmod tests {\n    mod nested;\n}\n";

    assert_eq!(
        section_modules(mod_rs),
        ["by_model", "by_step", "by_session", "by_gap"]
    );
}

#[test]
fn an_import_names_a_section_in_a_path_a_group_or_over_several_lines() {
    let sections = ["by_model", "by_session"];

    for source in [
        "use super::by_model::Figures;",
        "use super::{SessionGroups, by_model::Figures};",
        "use super::{\n    SessionGroups,\n    by_model::Figures,\n};",
        "use super::super::by_model::Figures;",
    ] {
        assert_eq!(
            imported_sections(source, &sections),
            ["by_model"],
            "{source}"
        );
    }
}

#[test]
fn an_import_of_shared_code_or_of_the_parent_is_not_a_section_import() {
    let sections = ["by_model", "by_session"];
    let source = "use super::figures::Figures;\nuse super::{SessionGroups, thousands};\n\
                  use crate::db;\nlet by_model = 1;\nmod tests {\n    use super::*;\n}\n";

    assert!(imported_sections(source, &sections).is_empty());
}

// Helpers.

/// The modules of `src/cache_report/` that sections share, and so may import.
const SHARED_MODULES: [&str; 4] = ["steps", "columns", "figures", "session_groups"];

/// The modules `mod.rs` declares with `mod name;` (whatever its visibility, and
/// with or without a trailing comment), minus the shared ones.
fn section_modules(mod_rs: &str) -> Vec<&str> {
    mod_rs
        .lines()
        .filter_map(|line| {
            let declaration = line.split("//").next()?.trim_end().strip_suffix(';')?;
            let mut words = declaration.rsplit(' ');
            let name = words.next()?;
            let is_top_level_mod = words.next() == Some("mod") && !declaration.starts_with(' ');
            is_top_level_mod.then_some(name)
        })
        .filter(|name| !SHARED_MODULES.contains(name))
        .collect()
}

/// The sections that a `use super::...;` statement of `source` names, in
/// whichever form it is written (a path, a group, over several lines).
fn imported_sections<'a>(source: &str, sections: &[&'a str]) -> Vec<&'a str> {
    let words: Vec<&str> = source
        .split("use super::")
        .skip(1)
        .flat_map(|rest| {
            let statement = rest
                .split_once(';')
                .map_or(rest, |(statement, _)| statement);
            statement.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        })
        .collect();
    sections
        .iter()
        .copied()
        .filter(|section| words.contains(section))
        .collect()
}
