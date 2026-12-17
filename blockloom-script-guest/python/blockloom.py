"""Blockloom's Python binding: one stable import over componentize-py's
generated modules, whose layout changed between releases.

    from blockloom import acts, sensors, script

    @script
    class Entry:
        def start(self): ...

`script` registers the class as the `entry` export. Older componentize-py
found a class named `Entry` by name, so keep that name.
"""

from importlib.util import find_spec

if find_spec("wit") is not None:
    # Current componentize-py: a `wit` package, interfaces by full name.
    from wit.imports.blockloom.script_v0_2 import (  # noqa: F401
        acts,
        lifecycle,
        lists,
        physics,
        plugins,
        sensors,
        state,
        texts,
        vars,
    )
    from wit.exports.blockloom.script_v0_2 import entry as _entry

    def script(cls):
        """Registers `cls` as the script's entry."""
        return _entry.guest(cls)

else:
    # Earlier releases: `wit_world`, interfaces by short name.
    from wit_world.imports import (  # noqa: F401
        acts,
        lifecycle,
        lists,
        physics,
        plugins,
        sensors,
        state,
        texts,
        vars,
    )

    def script(cls):
        """Earlier releases find the class by its name, `Entry`."""
        return cls
