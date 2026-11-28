//! Start with Windows: the `Daymark Desktop` value under
//! `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.

use auto_launch::{AutoLaunchBuilder, WindowsEnableMode};

/// The registry value name.
const ENTRY_NAME: &str = "Daymark Desktop";

/// The command stored in the Run key. `auto-launch` writes the path as given, so it is quoted
/// here: an unquoted path with spaces would not start.
fn run_command(exe: &std::path::Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Adds or removes the autostart entry for the running executable.
pub fn set_autostart(enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("could not find daymark.exe: {e}"))?;
    let launcher = AutoLaunchBuilder::new()
        .set_app_name(ENTRY_NAME)
        .set_app_path(&run_command(&exe))
        .set_windows_enable_mode(WindowsEnableMode::CurrentUser)
        .build()
        .map_err(|e| format!("autostart: {e}"))?;
    let result = if enabled {
        launcher.enable()
    } else {
        launcher.disable()
    };
    result.map_err(|e| format!("autostart: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_quotes_paths_with_spaces() {
        let exe = std::path::Path::new(r"C:\Program Files\Daymark\daymark.exe");
        assert_eq!(
            run_command(exe),
            r#""C:\Program Files\Daymark\daymark.exe""#
        );
    }
}
