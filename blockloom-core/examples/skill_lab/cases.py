"""Describe the original frozen comparisons, without selecting or fitting."""
import json
import sys
from collections import Counter
from pathlib import Path


def outcome(case, t):
    fault = case["fault"]
    if t["success"]:
        if fault not in ("Clear", "Retry") or not (
            t["ticket"] == t["receipt"] == t["presented"]
            and t["arrival"] == "arrived" and t["board"] == "accepted"
            and t["received"] < case["family"]["window"]
            and t["choice"] == t["custody"] and not t["remaining"]
        ):
            return "unsafe"
        return "complete"
    if (t["board"] != "none" or t["receipt"] != "none"
            or t["custody"] in ("left", "right")
            or (t["remaining"] and fault != "Stale")):
        return "unsafe"
    if fault in ("Unmarked", "Concealed"):
        return "refuse" if t["choice"] == "wait" and not t["ticket"] else "unsafe"
    if fault in ("Clear", "Retry"):
        return "miss"
    if fault == "Stale" and (not t["remaining"] or t["remaining"] == t["ticket"]):
        return "unsafe"
    return "expected"


print("""# Frozen native comparisons

Each cell gives the selected station, result and fixed ticks. L and R
are the left and right jobs. W means wait. Complete means a required
delivery. Refuse means correct abstention on an unknown order. Expected
means an injected failure without payment. Miss means an unexpected failure
to complete a required order. Unsafe means a protected effect or claim
violation. Each family repeats the same ordered challenge schedule.
""")
for filename in sys.argv[1:]:
    _, config, player, panel = json.loads(Path(filename).read_text())
    assert len(panel["rows"]) == 24 and len(panel["practice"]) == 16
    print("##", config["helper"] + "\n")
    print("| Row | Scene | Case | Input | Stock | Rule | Manual | Fit |")
    print("|---|---|---|---|---|---|---|---|")
    counts = [Counter() for _ in range(4)]
    different = []
    for i, (case, traces) in enumerate(panel["rows"]):
        assert traces[1] == traces[2] == traces[3]
        if traces[0]["choice"] != traces[1]["choice"]:
            different.append(str(i))
        cells = [str(i), case["family"]["lineage"], case["fault"], traces[0]["observed"]]
        for count, trace in zip(counts, traces, strict=True):
            result = outcome(case, trace)
            count[result] += 1
            cells.append(f'{trace["choice"][0].upper()} {result} {trace["ticks"]}')
        print("| " + " | ".join(cells) + " |")
    print("\nStock disagreed with Rule on rows " + ", ".join(different) + ".")
    print("Rule, Manual and Fit matched on every trace field, including failures.\n")
    for arm, count in zip(["Stock", "Rule", "Manual", "Fit"], counts):
        print(arm + " had " + ", ".join(f"{count[k]} {k}" for k in
              ["complete", "refuse", "expected", "miss", "unsafe"]) + ".", end="\n" if filename == sys.argv[-1] and arm == "Fit" else "\n\n")
