//! A guest language's component, turned into something a browser can run.
//!
//! A browser has no component host, only its own WebAssembly. So a web build
//! hands each component to `js-component-bindgen` (what `jco transpile` runs),
//! which splits it into plain core wasm modules plus a JS file that wires them
//! together and lifts and lowers every WIT value. The web player evaluates
//! that file (see `blockloom-runtime`'s browser host) and supplies the
//! imports: Blockloom's own interfaces, and a small WASI that grants no files,
//! network or environment, as the desktop host grants none.
//!
//! The files land in `.blockloom/build/components/<name>/`, where the page
//! compiles every core module like a script's and mounts the JS as a game
//! file.

use std::path::{Path, PathBuf};

/// Where a component script's browser files go, relative to the game folder.
pub const COMPONENTS_DIR: &str = "components";

/// The folder in `game` that holds the browser files for the script at
/// `relative`, named as the script's own module would be.
pub fn dir(game: &Path, relative: &str) -> PathBuf {
    super::build_dir(game)
        .join(COMPONENTS_DIR)
        .join(name(relative))
}

/// The name a script's browser files carry: its module's, without `.wasm`.
pub fn name(relative: &str) -> String {
    let library = super::library_path_for(Path::new(""), relative, Some(super::WEB_TARGET));
    library
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "script".to_string())
}

/// The JS file that instantiates the script at `relative`, in `game`.
pub fn script(game: &Path, relative: &str) -> PathBuf {
    dir(game, relative).join(format!("{}.js", name(relative)))
}

/// One file of a component turned for the browser: its name in the
/// component's folder, and its bytes.
pub type File = (String, Vec<u8>);

/// Turns `component` into core wasm modules and the JS that runs them. The
/// JS is a function body that returns jco's synchronous `instantiate`, so
/// the player can make it with `new Function` and call it in a worker or on
/// the page, where a module `import` would have to wait.
#[cfg(not(target_arch = "wasm32"))]
pub fn transpile(component: &[u8], name: &str) -> Result<Vec<File>, String> {
    use js_component_bindgen::{InstantiationMode, TranspileOpts};
    let run = |exceptions: bool| {
        js_component_bindgen::transpile(
            component,
            TranspileOpts {
                name: name.to_string(),
                no_typescript: true,
                instantiation_mode: Some(InstantiationMode::Sync),
                no_namespaced_exports: true,
                supports_wasm_exnref: exceptions,
                ..Default::default()
            },
        )
    };
    // Exception handling stays off unless the component uses it (Kotlin
    // does): with it on, every call is wrapped for it, which older
    // browsers can't run.
    let transpiled = match run(false) {
        Err(error) if format!("{error:#}").contains("exceptions proposal") => run(true),
        other => other,
    }
    .map_err(|error| format!("couldn't turn it into browser code: {error:#}"))?;
    let script = format!("{name}.js");
    let mut files = Vec::new();
    for (file, bytes) in transpiled.files {
        if file == script {
            let source =
                String::from_utf8(bytes).map_err(|_| "its browser code isn't UTF-8".to_string())?;
            files.push((file, classic(&source)?.into_bytes()));
        } else if file.ends_with(".wasm") {
            files.push((file, bytes));
        }
    }
    if !files.iter().any(|(file, _)| *file == script) {
        return Err("couldn't turn it into browser code: no script came out".to_string());
    }
    Ok(files)
}

/// A browser can't run the bindgen, so only a desktop editor turns
/// components for the web.
#[cfg(target_arch = "wasm32")]
pub fn transpile(_component: &[u8], _name: &str) -> Result<Vec<File>, String> {
    Err("only a desktop editor can turn it into browser code".to_string())
}

/// jco's ES module as a function body: its two exports become plain
/// declarations and the body returns `instantiate`. Anything else that
/// needs a module (an `import`, another export) is refused, since a
/// function body can't hold it.
#[cfg(not(target_arch = "wasm32"))]
fn classic(source: &str) -> Result<String, String> {
    let mut out = String::with_capacity(source.len() + 32);
    for line in source.lines() {
        let line = if let Some(rest) = line.strip_prefix("export function instantiate(") {
            out.push_str("function instantiate(");
            out.push_str(rest);
            out.push('\n');
            continue;
        } else if let Some(rest) = line.strip_prefix("export const ") {
            out.push_str("const ");
            rest
        } else if line.starts_with("export ") || line.starts_with("import ") {
            return Err(format!(
                "its browser code needs a module (`{}`), which the player can't load",
                line.chars().take(60).collect::<String>()
            ));
        } else {
            line
        };
        out.push_str(line);
        out.push('\n');
    }
    if !out.contains("function instantiate(") {
        return Err("its browser code has no instantiate function".to_string());
    }
    out.push_str("return instantiate;\n");
    Ok(out)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_files_go_under_the_name_the_script_module_would_have() {
        let game = Path::new("game");
        assert_eq!(name("assets/scripts/walker.py"), "walker");
        assert_eq!(
            script(game, "assets/scripts/walker.py"),
            super::super::build_dir(game).join("components/walker/walker.js")
        );
    }

    #[test]
    fn a_module_becomes_a_body_returning_instantiate() {
        let body = classic(
            "\"use components\";\nexport function instantiate(a, b) {\n  return 1;\n}\nexport const _util = {};\n",
        )
        .unwrap();
        assert!(body.contains("\nfunction instantiate(a, b) {"));
        assert!(body.contains("\nconst _util = {};"));
        assert!(body.ends_with("return instantiate;\n"));
        let error = classic("import x from 'y';\nexport function instantiate() {}\n").unwrap_err();
        assert!(error.contains("needs a module"), "{error}");
    }

    /// The smallest component worth turning: one core module, instantiated.
    pub(crate) fn tiny_component() -> Vec<u8> {
        wat::parse_str(
            r#"(component
                (core module $m (func (export "f")))
                (core instance (instantiate $m)))"#,
        )
        .unwrap()
    }

    #[test]
    fn a_component_turns_into_a_script_and_its_core_modules() {
        let files = transpile(&tiny_component(), "walker").unwrap();
        let (_, js) = files.iter().find(|(file, _)| file == "walker.js").unwrap();
        let js = std::str::from_utf8(js).unwrap();
        assert!(js.contains("function instantiate("), "{js}");
        assert!(!js.contains("export "), "{js}");
        assert!(js.ends_with("return instantiate;\n"));
        assert!(
            files
                .iter()
                .any(|(file, bytes)| file.ends_with(".wasm") && bytes.starts_with(b"\0asm\x01\0")),
            "{:?}",
            files.iter().map(|(file, _)| file).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_core_module_is_not_a_component_to_turn() {
        let error = transpile(b"\0asm\x01\0\0\0", "x").unwrap_err();
        assert!(
            error.contains("couldn't turn it into browser code"),
            "{error}"
        );
    }
}
