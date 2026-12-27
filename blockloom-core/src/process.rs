//! Background child processes used by desktop tooling.

use std::ffi::OsStr;
use std::process::Command;

/// An MCP session runs a copy of the shell to keep the original unlocked.
pub fn editor_directory() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if exe.file_stem() == Some(OsStr::new("blockloom-shell"))
        && let Some(source) =
            std::env::var_os("BLOCKLOOM_STAGED_SHELL_SOURCE").map(std::path::PathBuf::from)
        && source.is_absolute()
        && source.is_file()
    {
        return source.parent().map(std::path::Path::to_path_buf);
    }
    exe.parent().map(std::path::Path::to_path_buf)
}

pub fn background_command(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    protect_signing_environment(&mut command);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW avoids stealing focus.
    }
    command
}

/// Pass signing credentials only to the tools that explicitly request them.
pub(crate) fn protect_signing_environment(command: &mut Command) {
    for key in [
        crate::android::STORE_PASS_ENV,
        crate::android::KEY_PASS_ENV,
        "BLOCKLOOM_PLAY_ACCESS_TOKEN",
    ] {
        if !command.get_envs().any(|(name, _)| name == key) {
            command.env_remove(key);
        }
    }
}

#[test]
fn background_tools_never_inherit_play_credentials() {
    for command in [
        background_command("adb"),
        crate::script::rustc_command(),
        crate::script::lang::tool_command("clang"),
    ] {
        for key in [
            crate::android::STORE_PASS_ENV,
            crate::android::KEY_PASS_ENV,
            "BLOCKLOOM_PLAY_ACCESS_TOKEN",
        ] {
            assert!(
                command
                    .get_envs()
                    .any(|(name, value)| name == key && value.is_none())
            );
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn background_child_has_no_console() {
        let output = background_command(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "process::tests::check_child_console",
                "--nocapture",
            ])
            .env("BLOCKLOOM_TEST_CHILD_CONSOLE", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }

    #[test]
    fn check_child_console() {
        if std::env::var_os("BLOCKLOOM_TEST_CHILD_CONSOLE").is_none() {
            return;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetConsoleWindow() -> *mut std::ffi::c_void;
        }
        assert!(unsafe { GetConsoleWindow() }.is_null());
    }
}
