#!/usr/bin/env python3
"""A C and C++ compiler for another desktop, for the engine's native parts.

Zig carries clang and the C libraries of Windows and Linux, so any computer
can compile for both. Cargo and CMake expect plain compilers with their own
names, so `environment` writes small launchers that come back here.

Run by a launcher: cross_tools.py TOOL ZIG TARGET ARGUMENTS...
"""

import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

from replace import host_target

# Rust's target, then Zig's. The glibc is the oldest the player supports.
ZIG_TARGETS = {
    "x86_64-pc-windows-gnullvm": "x86_64-windows-gnu",
    "x86_64-unknown-linux-gnu": "x86_64-linux-gnu.2.39",
}
CMAKE_SYSTEMS = {"windows": "Windows", "linux": "Linux"}
# Linux libraries the engine asks pkg-config for, and what links them.
PACKAGES = {"alsa": "asound", "libudev": "udev"}
# Windows' own libraries the engine names, beyond the ones Rust brings.
WINDOWS_LIBRARIES = ("advapi32 avrt bcrypt cfgmgr32 credui crypt32 d3d11 d3d12 dbghelp dwmapi dxgi gdi32 hid imm32 "
                     "iphlpapi ncrypt ole32 oleaut32 opengl32 pdh powrprof propsys psapi secur32 setupapi shell32 "
                     "shlwapi uxtheme version winmm").split()
LINUX_LOADER = "/lib64/ld-linux-x86-64.so.2"
TOOLS = ("cc", "c++", "ar", "ranlib", "rc", "pkg-config", "rust-lld")


def compile_arguments(arguments):
    """Drops the flags that name the target clang's way, since Zig has its own."""
    return [word for word in arguments if not re.match(r"--target=|-m64$|-gdwarf-", word)]


def run_tool(tool, zig, target, arguments):
    if tool in ("cc", "c++"):
        # Zig traps undefined behaviour by default, which libraries here rely on not happening.
        command = [zig, tool, "-target", target, "-mcpu=x86_64", "-fno-sanitize=undefined",
                   *compile_arguments(arguments)]
    elif tool == "pkg-config":
        return pkg_config(arguments)
    elif tool == "rust-lld":
        return link(arguments)
    else:
        command = [zig, tool, *arguments]
    return subprocess.call(command)


def pkg_config(arguments):
    names = [name for name in PACKAGES if any(word.split()[0] == name for word in arguments if word)]
    if len(names) != 1:
        print("Not a library Blockloom's engine links", file=sys.stderr)
        return 1
    if "--modversion" in arguments:
        print("999")
    elif "--libs" in arguments:
        print(f"-l{PACKAGES[names[0]]}")
    return 0


def without_closing_backslashes(arguments):
    """The lines of an argument file with no backslash before a closing quote."""
    return re.sub(rb'\\+"(?=\r?$)', b'"', arguments, flags=re.MULTILINE)


def link(arguments):
    """Runs rustc's own linker. On Windows rustc writes its arguments into a
    file and quotes each as it is, so a folder ending in a backslash, as
    BoringSSL's does, would hide everything after it."""
    if os.name == "nt":
        for file in (Path(word[1:]) for word in arguments if word.startswith("@")):
            file.write_bytes(without_closing_backslashes(file.read_bytes()))
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    suffix = ".exe" if os.name == "nt" else ""
    return subprocess.call([sysroot / "lib/rustlib" / host_target() / f"bin/rust-lld{suffix}", *arguments])


# A program and not a script, since Windows runs those through a shell that
# changes quotes and stops at 8191 characters.
LAUNCHER = """fn main() {
    let me = std::env::current_exe().expect("no path to this program");
    let command = std::fs::read_to_string(me.with_file_name("launcher.txt")).expect("no launcher.txt");
    let mut words = command.lines();
    let status = std::process::Command::new(words.next().unwrap())
        .arg(words.next().unwrap())
        .arg(me.file_stem().unwrap())
        .args(words)
        .args(std::env::args_os().skip(1))
        .status()
        .expect("couldn't run Zig");
    std::process::exit(status.code().unwrap_or(1));
}
"""


def launchers(folder, zig, target):
    """Programs in `folder` that run `run_tool`, by the name of their tool."""
    folder.mkdir(parents=True, exist_ok=True)
    source = folder / "launcher.rs"
    source.write_text(LAUNCHER)
    command = [sys.executable, Path(__file__).resolve(), zig, target]
    (folder / "launcher.txt").write_text("\n".join(map(str, command)), encoding="utf-8")
    suffix = ".exe" if os.name == "nt" else ""
    program = folder / f"launcher{suffix}"
    # Cargo's setting, for a shell where another link.exe comes before Microsoft's.
    linker = os.environ.get(f"CARGO_TARGET_{host_target().upper().replace('-', '_')}_LINKER")
    subprocess.check_call(["rustc", "-O", str(source), "-o", str(program),
                           *([f"-Clinker={linker}"] if linker else [])])
    tools = {tool: folder / f"{tool}{suffix}" for tool in TOOLS}
    for path in tools.values():
        shutil.copy2(program, path)
    return tools


def zig_library(zig):
    text = subprocess.check_output([str(zig), "env"], text=True)
    return Path(re.search(r'lib_dir"?\s*[=:]\s*"([^"]+)"', text)[1].replace("\\\\", "\\"))


def headers(folder, zig, target):
    """Where Zig finds C headers for `target`, which bindgen's clang is told."""
    empty = folder / "empty.c"
    empty.write_text("")
    log = subprocess.run([str(zig), "cc", "-target", target, "-E", "-v", str(empty)],
                         check=True, capture_output=True, text=True).stderr
    listed = log.split("#include <...> search starts here:")[1].split("End of search list.")[0]
    return [Path(line.strip()) for line in listed.splitlines() if line.strip()]


def environment(rust_target, zig, folder):
    """Writes the launchers into `folder` and returns the variables that make
    Cargo's build scripts compile native code for `rust_target` with them."""
    target = ZIG_TARGETS[rust_target]
    folder = folder.resolve()
    tools = launchers(folder, zig, target)
    system = "windows" if "windows" in rust_target else "linux"
    names = {"CMAKE_C_COMPILER": "cc", "CMAKE_CXX_COMPILER": "c++", "CMAKE_AR": "ar", "CMAKE_RANLIB": "ranlib"}
    toolchain = folder / "toolchain.cmake"
    toolchain.write_text("".join(f"{line}\n" for line in [
        f"set(CMAKE_SYSTEM_NAME {CMAKE_SYSTEMS[system]})",
        "set(CMAKE_SYSTEM_PROCESSOR x86_64)",
        *(f'set({name} "{tools[tool].as_posix()}")' for name, tool in names.items()),
        # The cmake crate names the C compiler for resources, which Zig keeps
        # apart. An archive holds objects, so they become some.
        f'set(CMAKE_RC_COMPILE_OBJECT "\\"{tools["rc"].as_posix()}\\" /:output-format coff /fo <OBJECT> '
        '<DEFINES> <INCLUDES> -- <SOURCE>")',
        # Programs can't be linked or run here, and libraries are all that's wanted.
        "set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)",
        'set(OPENSSL_NO_ASM YES CACHE BOOL "" FORCE)',
    ]))
    clang = "x86_64-w64-mingw32" if system == "windows" else "x86_64-unknown-linux-gnu"
    key = rust_target.replace("-", "_")
    return {
        f"CC_{key}": str(tools["cc"]),
        f"CXX_{key}": str(tools["c++"]),
        f"AR_{key}": str(tools["ar"]),
        f"RANLIB_{key}": str(tools["ranlib"]),
        f"CXXSTDLIB_{key}": "c++",
        f"CMAKE_TOOLCHAIN_FILE_{key}": str(toolchain),
        f"BINDGEN_EXTRA_CLANG_ARGS_{key}": " ".join(
            [f"--target={clang}", "-nostdinc",
             *(f'-isystem "{path.as_posix()}"' for path in headers(folder, zig, target))]),
        f"CARGO_TARGET_{key.upper()}_LINKER": str(tools["rust-lld"]),
        "CMAKE_GENERATOR": "Ninja",
        f"PKG_CONFIG_{key}": str(tools["pkg-config"]),
        "PKG_CONFIG_ALLOW_CROSS": "1",
        # winapi's own import libraries are for the GNU target only.
        "WINAPI_NO_BUNDLED_LIBRARIES": "1",
    }


def linked_files(log):
    """The objects and libraries in the last link Zig prints, by name."""
    link = [line for line in log.splitlines() if re.match(r"(lld-link|ld\.lld) ", line)][-1]
    words = [quoted or word for quoted, word in re.findall(r'"([^"]+)"|(\S+)', link)]
    paths = [Path(word) for word in words if re.search(r"\.(o|obj|a|lib)$", word)]
    return {path.name.lower(): path for path in paths}


def windows_libraries(zig, output, work):
    """Import libraries for `WINDOWS_LIBRARIES`, from the lists of names Zig carries."""
    lists = zig_library(zig) / "libc/mingw"
    for name in WINDOWS_LIBRARIES:
        plain = next((path for folder in ("lib64", "lib-common") if (path := lists / folder / f"{name}.def").is_file()),
                     None)
        definition = plain or work / f"{name}.def"
        if not plain:
            source = lists / "lib-common" / f"{name}.def.in"
            subprocess.check_call([str(zig), "cc", "-target", "x86_64-windows-gnu", "-E", "-P", "-x", "c", "-w",
                                   "-DDEF_X64", "-I", str(lists / "def-include"), str(source), "-o", str(definition)])
        subprocess.check_call([str(zig), "dlltool", "-m", "i386:x86-64", "-d", str(definition),
                               "-l", str(output / f"lib{name}.a")])


def native_libraries(rust_target, zig, output, work):
    """Puts what a program with C++ in it links into `output`: the C++
    library Zig builds, and Linux's program startup. Returns rustc flags."""
    target = ZIG_TARGETS[rust_target]
    source = work / "probe.cpp"
    source.write_text("#include <string>\n#include <iostream>\nint main(int n, char **v)"
                      " { try { std::cout << std::string(v[0]); if (n > 9) throw 1; } catch (int) {} }\n")
    command = [str(zig), "c++", "-target", target, "-mcpu=x86_64", "-O2", str(source), "-o", str(work / "probe.exe")]
    if "linux" in rust_target:
        command.append("-pie")
    log = subprocess.run(command, check=True, capture_output=True, text=True,
                         env={**os.environ, "ZIG_VERBOSE_LINK": "1"})
    files = linked_files(log.stdout + log.stderr)
    output.mkdir(parents=True, exist_ok=True)

    def take(name, *zig_names):
        found = next((files[wanted] for wanted in zig_names if wanted in files), None)
        if not found:
            raise ValueError(f"Zig linked no {name}: found {', '.join(files)}")
        shutil.copyfile(found, output / name)

    take("libc++.a", "libc++.a", "c++.lib")
    take("libc++abi.a", "libc++abi.a", "c++abi.lib")
    # Crates that name GNU's C++ library get this one.
    if "windows" in rust_target:
        shutil.copyfile(output / "libc++.a", output / "libstdc++.a")
        windows_libraries(zig, output, work)
        # POSIX threads, which BoringSSL uses with MinGW, are in these two.
        take("libpthread.a", "libmingw32.lib")
        take("libzigc.a", "zigc.lib")
        return ["-Clink-arg=-lc++abi", "-Clink-arg=-lpthread", "-Clink-arg=-lzigc"]
    (output / "libstdc++.a").write_text("INPUT ( -lc++ -lc++abi )\n")
    take("Scrt1.o", "scrt1.o")
    take("libc_nonshared.a", "libc_nonshared.a")
    return ["-Clink-arg={native}/Scrt1.o", "-Clink-arg=-lc++abi", "-Clink-arg=-lc_nonshared",
            f"-Clink-arg=--dynamic-linker={LINUX_LOADER}"]


if __name__ == "__main__":
    sys.exit(run_tool(sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4:]))
