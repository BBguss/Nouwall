//! The command Windows runs at sign-in (`HKCU\...\CurrentVersion\Run`).

use std::path::Path;

/// The command that starts `exe`.
pub fn command(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Program and arguments of a command line.
fn split(command: &str) -> (&str, &str) {
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split_once('"').unwrap_or((rest, ""));
    }
    // Without quotes the path may still contain spaces, so look for its end.
    match command.to_ascii_lowercase().find(".exe") {
        Some(i) => command.split_at(i + 4),
        None => command.split_once(' ').unwrap_or((command, "")),
    }
}

/// The command to store instead when the stored one starts another program than
/// `exe`, for example because the folder was moved. Arguments are kept.
pub fn repaired(stored: &str, exe: &Path) -> Option<String> {
    let (program, args) = split(stored);
    let path = |s: &str| s.replace('/', "\\").to_lowercase();
    if path(program) == path(&exe.to_string_lossy()) {
        return None;
    }
    let args = args.trim();
    Some(if args.is_empty() { command(exe) } else { format!("{} {args}", command(exe)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"D:\Apps\nou wall\nouwall.exe";

    fn repair(stored: &str) -> Option<String> {
        repaired(stored, Path::new(EXE))
    }

    #[test]
    fn the_right_command_is_left_alone() {
        assert_eq!(repair(&command(Path::new(EXE))), None);
        assert_eq!(repair(r#""d:\apps\NOU WALL\Nouwall.EXE""#), None);
        assert_eq!(repair(r"D:\Apps\nou wall\nouwall.exe"), None);
        assert_eq!(repair(r#" "D:/Apps/nou wall/nouwall.exe" --verbose "#), None);
    }

    #[test]
    fn another_program_is_replaced() {
        let new = r#""D:\Apps\nou wall\nouwall.exe""#;
        assert_eq!(repair(r#""C:\Old\nouwall.exe""#).as_deref(), Some(new));
        // 0.1.0 could register the console program.
        assert_eq!(repair(r#""D:\Apps\nou wall\nouwallctl.exe""#).as_deref(), Some(new));
        assert_eq!(repair("").as_deref(), Some(new));
        assert_eq!(repair(r#""C:\Old\nouwall.exe" run --verbose"#), Some(format!("{new} run --verbose")));
        assert_eq!(repair(r"C:\Old folder\nouwall.exe -v"), Some(format!("{new} -v")));
    }
}
