"""Link-time stand-ins for a platform's system libraries.

A linker only needs a shared library's names and versions. These write files
with nothing else in them, so a game can be linked for Linux or macOS from
another system without shipping glibc or Apple's SDK.
"""

import re
import struct
import subprocess
from pathlib import Path

ELF_SECTIONS = {"tls_object": '.section .tbss,"awT",@nobits', "function": ".text", "object": ".bss"}
# What compiled Rust calls beyond the standard library's own imports: float
# operations and block copies the compiler turns into library calls.
C_MATH = ("acos acosh asin asinh atan atan2 atanh cbrt ceil copysign cos cosh erf erfc exp exp2 expm1 fabs fdim "
          "floor fma fmax fmin fmod frexp hypot ldexp lgamma lgamma_r log log10 log1p log2 modf nearbyint nextafter "
          "pow remainder rint round roundeven scalbn sin sinh sqrt tan tanh tgamma trunc").split()
C_MEMORY = ("bcmp bzero memchr memcmp memcpy memmove memset memset_pattern16 strlen "
            "__sincos_stret __sincosf_stret __exp10 __exp10f").split()


def elf_symbols(dump):
    """`objdump -T` lines as (version, name, kind, weak, size), default versions only."""
    found = []
    for line in dump.splitlines():
        match = re.match(r"^[0-9a-f]{8,16} (.{7}) (\S+)\t([0-9a-f]{8,16}) (.*)$", line)
        if not match or match[2] in ("*UND*", "*ABS*"):
            continue
        words = [word for word in match[4].split() if not word.startswith(".")]
        # An older version kept for old programs is shown in brackets.
        if not words or len(words) > 2 or words[0].startswith("("):
            continue
        version, name = words if len(words) == 2 else (None, words[0])
        if match[2] in (".tbss", ".tdata"):
            kind = "tls_object"
        else:
            kind = "function" if set(match[1]) & {"F", "i"} else "object"
        size = 1 if kind == "function" else max(int(match[3], 16), 1)
        found.append((None if version == "Base" else version, name, kind, "w" in match[1], size))
    return found


def elf_source(symbols):
    """The assembly and version script of a library that only has `symbols`."""
    lines = []
    versions = {}
    for version, name, kind, weak, size in symbols:
        lines += [ELF_SECTIONS[kind], f"{'.weak' if weak else '.globl'} {name}", f".type {name},@{kind}",
                  f".size {name},{size}", f"{name}: .zero {size}"]
        if version:
            versions.setdefault(version, []).append(name)
    script = "".join(f"{version} {{ global: {' '.join(f'{chr(34)}{n}{chr(34)};' for n in names)} }};\n"
                     for version, names in versions.items())
    return "\n".join(lines) + "\n", script


def elf_stub(library, output, work, compiler="cc"):
    """Writes `output`, a stand-in for the installed `library`. Needs binutils."""
    headers = subprocess.check_output(["objdump", "-p", str(library)], text=True)
    soname = re.search(r"SONAME\s+(\S+)", headers)
    if not soname:
        raise ValueError(f"{library} has no SONAME: name the shared library itself, not a linker script")
    source, script = elf_source(elf_symbols(subprocess.check_output(["objdump", "-T", str(library)], text=True)))
    (work / "stub.s").write_text(source)
    (work / "stub.map").write_text(script)
    command = [compiler, "-shared", "-nostdlib", f"-Wl,-soname,{soname[1]}", "-Wl,--hash-style=gnu",
               "-Wl,--build-id=none", "-s", "-o", str(output), str(work / "stub.s")]
    if script:
        command.append(f"-Wl,--version-script={work / 'stub.map'}")
    subprocess.run(command, check=True)
    output.chmod(0o644)


def installed(name):
    """Where the C compiler finds the shared library `name`."""
    found = Path(subprocess.check_output(["cc", f"-print-file-name={name}"], text=True).strip())
    if not found.is_file():
        raise ValueError(f"{name} isn't installed: install its development package")
    return found.resolve()


def linux_stubs(output, work):
    """Everything a Rust library for x86-64 Linux (glibc) links with."""
    loader = "ld-linux-x86-64.so.2"
    for name, stub in (("libc.so.6", "libc.so.6"), ("libm.so.6", "libm.so"),
                       ("libgcc_s.so.1", "libgcc_s.so"), (loader, loader)):
        elf_stub(installed(name), output / stub, work)
    # Thread locals live in the loader, which glibc's own libc.so names this way.
    (output / "libc.so").write_text(f"INPUT ( libc.so.6 AS_NEEDED ( {loader} ) )\n")
    # Part of libc since glibc 2.34, still named by Rust's libc crate.
    for name in ("util", "rt", "pthread", "dl"):
        (output / f"lib{name}.a").write_bytes(b"!<arch>\n")


def macho_symbols(data):
    """(defined, undefined) external names in one 64-bit Mach-O object."""
    defined, undefined = set(), set()
    if len(data) < 32 or data[:4] != b"\xcf\xfa\xed\xfe":
        return defined, undefined
    offset = 32
    for _ in range(struct.unpack_from("<I", data, 16)[0]):
        command, size = struct.unpack_from("<II", data, offset)
        if command == 2:
            symbols, count, strings, _ = struct.unpack_from("<4I", data, offset + 8)
            for index in range(count):
                name_at, kind, _, _, _ = struct.unpack_from("<IBBHQ", data, symbols + index * 16)
                # Skip debug entries and names private to the object.
                if kind & 0xE0 or not kind & 1:
                    continue
                start = strings + name_at
                name = data[start:data.index(b"\0", start)].decode()
                (defined if kind & 0x0E else undefined).add(name)
        offset += size
    return defined, undefined


def archive_members(data):
    """The contents of each member of a Unix archive."""
    offset = 8
    while offset + 60 <= len(data):
        name = data[offset:offset + 16].decode("latin-1").strip()
        size = int(data[offset + 48:offset + 58])
        body = data[offset + 60:offset + 60 + size]
        # BSD archives keep a long name at the head of the member.
        yield body[int(name[3:]):] if name.startswith("#1/") else body
        offset += 60 + size + size % 2


def macos_imports(libraries):
    """Every system symbol the Rust libraries in `libraries` call."""
    defined, undefined = set(), set()
    for library in sorted(Path(libraries).glob("*.rlib")):
        for member in archive_members(library.read_bytes()):
            here, wanted = macho_symbols(member)
            defined |= here
            undefined |= wanted
    # Rust's own mangled names and the linker's section bounds come from elsewhere.
    return sorted(name for name in undefined - defined
                  if not name.startswith(("__R", "_rust_", "section$", "segment$")) and name != "___dso_handle")


def macos_stubs(libraries, output, arch):
    """Text stand-ins for libSystem and the names Rust links beside it."""
    names = set(macos_imports(libraries))
    if "_malloc" not in names:
        raise ValueError(f"No system calls found in {libraries}: pass the target's Rust library folder")
    names |= {"_" + name + suffix for name in C_MATH for suffix in ("", "f")} | {"_" + name for name in C_MEMORY}
    names.add("dyld_stub_binder")
    iconv = {name for name in names if name.startswith("_iconv") or name.startswith("_libiconv")}

    def stub(install, symbols):
        listed = ", ".join(f"'{name}'" for name in sorted(symbols))
        exports = f"exports:\n  - targets: [ {arch}-macos ]\n    symbols: [ {listed} ]\n" if symbols else ""
        return f"--- !tapi-tbd\ntbd-version: 4\ntargets: [ {arch}-macos ]\ninstall-name: '{install}'\n{exports}...\n"

    for name in ("System", "c", "m"):
        (output / f"lib{name}.tbd").write_text(stub("/usr/lib/libSystem.B.dylib", names - iconv))
    (output / "libiconv.tbd").write_text(stub("/usr/lib/libiconv.2.dylib", iconv))
