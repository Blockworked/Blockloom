# Skill Lab v1 export verification

Verified source `b532111e22496814727631daaa3715ed590e2b7e` before adding
routine bindings. Its only changes since the tested binaries at dbe26a16
were the guide and verifier. Opened a new copy of tests/skills/signal
outside the checkout, set up the manual Z comparison from the guide,
saved its review, applied and exported from Studio.

Ran `python tests/skills/verify.py PLAYER REVIEW PROJECT PACK` on Linux.
The fresh pack (SHA-256
`83ddceb9ff17206c2ea99272587ef98016b85b32fa9f588bc8ffe29036bf0dec`)
and cold project completed at 76 ticks, exit 0. Removing the terrain
collider failed at 248 as required. Substituting the disposable admission
pack (79 ticks, SHA-256
`bd2d4d97b5da414b60f9fcadb642da24feaf624da8ed03480ddc6250ef38f3c0`)
gave exit 1. A renamed copy still completed at 76 and escaped the original
check. This commit checks project, scene, bound actors and saved actor
behavior as well. Repeating the three runs yielded exits 0, 1 and 1.
The two negatives now fail at project identity. Regenerating skill-cases.md
from the preserved orchard and gatehouse reviews matched byte for byte.
