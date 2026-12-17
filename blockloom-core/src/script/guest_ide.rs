//! Editor support for scripts in a guest language (anything but Rust): the
//! errors of a guest build pinned to their lines, and each language's own
//! formatter. Rust keeps `ide.rs`, which reads cargo's JSON.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use super::ide::ScriptDiagnostic;
use super::lang::{self, Language};

/// Whether `relative` is built by a guest toolchain rather than rustc.
pub fn is_guest(relative: &str) -> bool {
    Language::of(relative).is_some_and(|l| !l.is_rust() && !l.is_prebuilt())
}

/// One guest script's build errors pinned to their lines. Empty means it
/// built, or this machine can't build the language (the run log says how to
/// get it). An error that names no line lands on line 1, so it still shows.
pub fn diagnostics_for(project_dir: &Path, relative: &str) -> Vec<ScriptDiagnostic> {
    let Some(language) = Language::of(relative) else {
        return Vec::new();
    };
    if language.available().is_err() {
        return Vec::new();
    }
    match lang::build_guest(project_dir, relative) {
        Ok(_) => Vec::new(),
        Err(error) => {
            let found = parse_build_errors(relative, language, &error);
            if !found.is_empty() {
                return found;
            }
            let message = error
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("the build failed")
                .to_string();
            vec![diagnostic(relative, 1, 1, "error", message)]
        }
    }
}

/// The names a build's output may call the script by: its own file name, or
/// the copy its language's `build.sh` makes in a scratch folder.
fn names_for(relative: &str, language: Language) -> Vec<String> {
    let own = relative.rsplit('/').next().unwrap_or(relative).to_string();
    let copy = match language {
        Language::Python => Some("guest.py"),
        Language::Go => Some("main.go"),
        Language::Kotlin => Some("Guest.kt"),
        Language::JavaScript | Language::TypeScript => Some("guest.mjs"),
        _ => None,
    };
    let mut names = vec![own];
    names.extend(copy.map(str::to_string));
    names
}

fn names_file(names: &[String], file: &str) -> bool {
    let file = file.trim_start_matches("file://");
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    names.iter().any(|name| name == base)
}

/// Reads the error shapes the guest toolchains print:
/// `file:line:col: error: message` (clang, TinyGo, esbuild),
/// `e: file:///file:line:col message` (Kotlin), `file(line,col): error CS0000:
/// message` (C#) and a Python traceback's `File "file", line N`.
pub fn parse_build_errors(relative: &str, language: Language, text: &str) -> Vec<ScriptDiagnostic> {
    let names = names_for(relative, language);
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    // esbuild names the error above its location.
    let mut last_error = None::<String>;
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim();
        if let Some(rest) = line.split("[ERROR]").nth(1) {
            last_error = Some(rest.trim().to_string());
            continue;
        }
        if let Some(d) = python_frame(&names, relative, line, &lines[i + 1..]) {
            found.push(d);
        } else if let Some(d) = csharp(&names, relative, line) {
            found.push(d);
        } else if let Some(mut d) = colon_form(&names, relative, line) {
            if d.message.is_empty() {
                d.message = last_error.take().unwrap_or_else(|| "error".to_string());
            }
            found.push(d);
        }
    }
    // A traceback names every frame in the script; the innermost is the error.
    if language == Language::Python && found.len() > 1 {
        let inner = found.len() - 1;
        found.drain(..inner);
    }
    found.dedup();
    found
}

fn colon_form(names: &[String], relative: &str, line: &str) -> Option<ScriptDiagnostic> {
    let (level, line) = match line.split_once(' ') {
        Some(("e:", rest)) => ("error", rest),
        Some(("w:", rest)) => ("warning", rest),
        _ => ("error", line),
    };
    let mut parts = line.splitn(4, ':');
    let mut file = parts.next()?.to_string();
    // `file:///tmp/x/Guest.kt` splits at its scheme.
    if file == "file" {
        file = parts.next()?.to_string();
        let rest: Vec<&str> = parts.collect();
        return colon_form(names, relative, &format!("{file}:{}", rest.join(":"))).map(|d| {
            ScriptDiagnostic {
                level: level.to_string(),
                ..d
            }
        });
    }
    if !names_file(names, &file) {
        return None;
    }
    let row: u32 = parts.next()?.trim().parse().ok()?;
    let rest = parts.next().unwrap_or("");
    // The column is the start of the rest when the rest begins with digits.
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let column: u32 = digits.parse().unwrap_or(1);
    let mut message = if digits.is_empty() {
        rest.to_string()
    } else {
        rest[digits.len()..].to_string()
    };
    if let Some(more) = parts.next() {
        message = format!("{message}:{more}");
    }
    let message = message.trim_start_matches(':').trim();
    let (level, message) = split_level(level, message);
    Some(diagnostic(relative, row, column, level, message))
}

fn csharp(names: &[String], relative: &str, line: &str) -> Option<ScriptDiagnostic> {
    let (file, rest) = line.split_once('(')?;
    let (place, rest) = rest.split_once(")")?;
    if !names_file(names, file) {
        return None;
    }
    let (row, column) = place.split_once(',')?;
    let rest = rest.trim_start_matches(':').trim();
    // Drop msbuild's trailing `[project.csproj]`.
    let rest = match rest.rfind(" [") {
        Some(at) if rest.ends_with(']') => &rest[..at],
        _ => rest,
    };
    let (level, message) = split_level("error", rest);
    Some(diagnostic(
        relative,
        row.trim().parse().ok()?,
        column.trim().parse().ok()?,
        level,
        message,
    ))
}

fn python_frame(
    names: &[String],
    relative: &str,
    line: &str,
    after: &[&str],
) -> Option<ScriptDiagnostic> {
    let rest = line.strip_prefix("File \"")?;
    let (file, rest) = rest.split_once('"')?;
    if !names_file(names, file) {
        return None;
    }
    let row: u32 = rest
        .trim_start_matches(',')
        .trim()
        .strip_prefix("line ")?
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()?;
    // The exception line follows the frames: `NameError: name 'x' ...`.
    let message = after
        .iter()
        .map(|l| l.trim())
        .find(|l| {
            l.split_once(':')
                .is_some_and(|(kind, _)| kind.ends_with("Error") || kind.ends_with("Exception"))
        })
        .unwrap_or("error")
        .to_string();
    Some(diagnostic(relative, row, 1, "error", message))
}

fn split_level<'a>(default: &'a str, message: &'a str) -> (&'a str, String) {
    for (prefix, level) in [
        ("fatal error", "error"),
        ("error", "error"),
        ("warning", "warning"),
        ("note", "warning"),
    ] {
        if let Some(rest) = message.strip_prefix(prefix) {
            // `error CS1002: ; expected` keeps its code.
            let rest = rest.trim_start_matches(':').trim();
            return (level, rest.to_string());
        }
    }
    (default, message.to_string())
}

fn diagnostic(
    relative: &str,
    line: u32,
    column: u32,
    level: &str,
    message: impl Into<String>,
) -> ScriptDiagnostic {
    ScriptDiagnostic {
        path: relative.to_string(),
        line,
        column,
        end_line: line,
        end_column: column,
        level: level.to_string(),
        message: message.into(),
    }
}

/// Formats a guest script's source with its language's usual formatter:
/// gofmt for Go, clang-format for C, C#, JavaScript and TypeScript, ruff (or
/// black) for Python. Kotlin has none here.
pub fn format_source(language: Language, source: &str) -> Result<String, String> {
    let file = format!("script.{}", language.extension());
    let assume = format!("--assume-filename={file}");
    let tries: &[(&str, &[&str])] = match language {
        Language::Rust => return super::ide::format_source(source),
        Language::Go => &[("gofmt", &[])],
        Language::C | Language::CSharp | Language::JavaScript | Language::TypeScript => {
            &[("clang-format", &[])]
        }
        Language::Python => &[
            ("ruff", &["format", "--stdin-filename", "script.py", "-"]),
            ("black", &["-q", "-"]),
        ],
        Language::Kotlin => {
            return Err(
                "Blockloom has no Kotlin formatter: format it in your own editor (Open in editor)"
                    .to_string(),
            );
        }
        Language::Prebuilt => {
            return Err("a prebuilt .wasm has no source to format".to_string());
        }
    };
    let mut missing = Vec::new();
    for (program, args) in tries {
        let mut command = lang::tool_command(program);
        command.args(*args);
        if *program == "clang-format" {
            command.arg(&assume);
        }
        match pipe(command, source) {
            Ok(formatted) => return Ok(formatted),
            Err(Pipe::Missing) => missing.push(*program),
            Err(Pipe::Failed(error)) => {
                return Err(format!("{program} couldn't format it: {error}"));
            }
        }
    }
    Err(format!(
        "formatting {} needs {}, which isn't on this machine: install it and try again",
        language.name(),
        missing.join(" or ")
    ))
}

enum Pipe {
    Missing,
    Failed(String),
}

fn pipe(mut command: Command, input: &str) -> Result<String, Pipe> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Pipe::Missing)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .map_err(|e| Pipe::Failed(e.to_string()))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| Pipe::Failed(e.to_string()))?;
    if !output.status.success() {
        return Err(Pipe::Failed(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| Pipe::Failed(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(relative: &str, language: Language, text: &str) -> ScriptDiagnostic {
        let found = parse_build_errors(relative, language, text);
        assert_eq!(found.len(), 1, "{found:?}");
        found.into_iter().next().unwrap()
    }

    #[test]
    fn clang_and_tinygo_errors_land_on_their_lines() {
        let d = one(
            "assets/scripts/walker.c",
            Language::C,
            "/p/assets/scripts/walker.c:7:3: error: use of undeclared identifier 'x'\n    7 |   x = 1;",
        );
        assert_eq!((d.line, d.column, d.level.as_str()), (7, 3, "error"));
        assert_eq!(d.message, "use of undeclared identifier 'x'");
        let d = one(
            "assets/scripts/walker.go",
            Language::Go,
            "# example.com/guest\n./main.go:12:2: undefined: say2",
        );
        assert_eq!((d.line, d.column), (12, 2));
        assert_eq!(d.message, "undefined: say2");
    }

    #[test]
    fn kotlin_and_csharp_errors_land_on_their_lines() {
        let d = one(
            "assets/scripts/walker.kt",
            Language::Kotlin,
            "e: file:///tmp/x/src/wasmWasiMain/kotlin/Guest.kt:5:31 Unresolved reference 'sayy'.",
        );
        assert_eq!((d.line, d.column, d.level.as_str()), (5, 31, "error"));
        assert_eq!(d.message, "Unresolved reference 'sayy'.");
        let d = one(
            "assets/scripts/walker.cs",
            Language::CSharp,
            "/p/assets/scripts/walker.cs(17,45): error CS1002: ; expected [/tmp/w/guest.csproj]",
        );
        assert_eq!((d.line, d.column), (17, 45));
        assert_eq!(d.message, "CS1002: ; expected");
    }

    #[test]
    fn esbuild_and_python_errors_land_on_their_lines() {
        let d = one(
            "assets/scripts/walker.ts",
            Language::TypeScript,
            "\u{2718} [ERROR] Expected \";\" but found \"x\"\n\n    assets/scripts/walker.ts:4:8:\n      4 \u{2502} let a x",
        );
        assert_eq!((d.line, d.column), (4, 8));
        assert_eq!(d.message, "Expected \";\" but found \"x\"");
        let d = one(
            "assets/scripts/walker.py",
            Language::Python,
            "Traceback (most recent call last):\n  File \"/tmp/w/guest.py\", line 3, in <module>\n    from blockloom import acts\n  File \"/tmp/w/guest.py\", line 9\n    def start(self)\nSyntaxError: expected ':'",
        );
        assert_eq!(d.line, 9);
        assert_eq!(d.message, "SyntaxError: expected ':'");
    }

    #[test]
    fn errors_in_other_files_are_not_the_scripts() {
        let found = parse_build_errors(
            "assets/scripts/walker.go",
            Language::Go,
            "/go/pkg/mod/x/y.go:3:1: something else",
        );
        assert!(found.is_empty());
    }
}
