const fs = require("fs");

const commit = process.argv[2];
if (!commit) {
  process.exit(0);
}

// The web Studio is its own workspace, so it carries its own pins.
for (const file of ["Cargo.toml", "blockloom-gpui/web/Cargo.toml"]) {
  const cargo = fs.readFileSync(file, "utf8");
  const next = cargo.replace(
    /((?:blockstitch-(?:core|qml|gpui|view)|accesskit_atspi_common) = \{ git = "https:\/\/github.com\/Blockworked\/blockstitch", rev = ")[^"]*(" \})/g,
    "$1" + commit + "$2",
  );
  if (next !== cargo) {
    fs.writeFileSync(file, next);
  }
}
