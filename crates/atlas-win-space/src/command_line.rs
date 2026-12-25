//! Commands as Windows keeps them in the registry: `"C:\…\atlas.exe" "%1"`.
//!
//! Plain `std`, so that the test runs on any system (`tests/install_files.rs`).

/// `None` for a path that quotes cannot hold.
pub(crate) fn write(program: &str, arguments: &str) -> Option<String> {
    let line = match arguments {
        "" => format!("\"{program}\""),
        _ => format!("\"{program}\" {arguments}"),
    };
    (!program.is_empty() && !program.contains('"')).then_some(line)
}

/// The program such a command starts. A text without quotes is taken for a bare path, spaces
/// included.
pub(crate) fn program(line: &str) -> Option<&str> {
    let program = match line.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0,
        None => line,
    };
    (!program.is_empty()).then_some(program)
}
