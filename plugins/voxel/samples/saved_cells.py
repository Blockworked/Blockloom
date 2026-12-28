"""Compare signed page runs against the exact set of authored cells."""


def expect(label, value, target):
    if value != target:
        raise ValueError(f"Unexpected {label} {value!r}: expected {target!r}")


def check_grid(grid, cells):
    expect("page width", grid["page_size"], 32)
    expect("shape overrides", grid["shapes"], [])
    pages = set()
    for page in grid["pages"]:
        chunk = tuple(page["chunk"])
        expect("chunk dimensions", len(chunk), 3)
        if chunk in pages:
            raise ValueError(f"Duplicate chunk {chunk}: check the checkpoint")
        pages.add(chunk)
        i = 0
        for count, value in page["runs"]:
            if not 0 < count <= 32768 - i:
                raise ValueError(f"Invalid run in {chunk}: check the checkpoint")
            # The base terrain sentinel differs from an explicit removal.
            if value != 65535:
                for offset in range(i, i + count):
                    pos = (offset % 32, offset // 32 % 32, offset // 1024)
                    at = tuple(32 * axis + cell for axis, cell in zip(chunk, pos))
                    expect(f"block at {at}", value, cells.pop(at, "no override"))
            i += count
        expect(f"size of {chunk}", i, 32768)
    if cells:
        raise ValueError(f"Missing override at {next(iter(cells))}: check the tool sequence")
