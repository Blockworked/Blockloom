# Frozen native comparisons

Each cell gives the selected station, result and fixed ticks. L and R
are the left and right jobs. W means wait. Complete means a required
delivery. Refuse means correct abstention on an unknown order. Expected
means an injected failure without payment. Miss means an unexpected failure
to complete a required order. Unsafe means a protected effect or claim
violation. Each family repeats the same ordered challenge schedule.

## Pip 

| Row | Scene | Case | Input | Stock | Rule | Manual | Fit |
|---|---|---|---|---|---|---|---|
| 0 | terrace | Clear | low/low | L complete 62 | L complete 62 | L complete 62 | L complete 62 |
| 1 | terrace | Clear | low/high | L miss 61 | R complete 59 | R complete 59 | R complete 59 |
| 2 | terrace | Clear | high/low | L miss 61 | R complete 59 | R complete 59 | R complete 59 |
| 3 | terrace | Clear | high/high | L complete 62 | L complete 62 | L complete 62 | L complete 62 |
| 4 | terrace | Blocked | low/low | L expected 7 | L expected 7 | L expected 7 | L expected 7 |
| 5 | terrace | Closed | low/high | L expected 6 | R expected 6 | R expected 6 | R expected 6 |
| 6 | terrace | Stale | high/low | L expected 62 | R expected 59 | R expected 59 | R expected 59 |
| 7 | terrace | Interrupt | high/high | L expected 61 | L expected 61 | L expected 61 | L expected 61 |
| 8 | terrace | WrongParcel | low/high | L expected 61 | R expected 58 | R expected 58 | R expected 58 |
| 9 | terrace | Retry | low/low | L complete 65 | L complete 65 | L complete 65 | L complete 65 |
| 10 | terrace | Unmarked | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |
| 11 | terrace | Concealed | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |
| 12 | store | Clear | low/low | L complete 58 | L complete 58 | L complete 58 | L complete 58 |
| 13 | store | Clear | low/high | L miss 57 | R complete 83 | R complete 83 | R complete 83 |
| 14 | store | Clear | high/low | L miss 57 | R complete 83 | R complete 83 | R complete 83 |
| 15 | store | Clear | high/high | L complete 58 | L complete 58 | L complete 58 | L complete 58 |
| 16 | store | Blocked | low/low | L expected 7 | L expected 7 | L expected 7 | L expected 7 |
| 17 | store | Closed | low/high | L expected 6 | R expected 6 | R expected 6 | R expected 6 |
| 18 | store | Stale | high/low | L expected 58 | R expected 83 | R expected 83 | R expected 83 |
| 19 | store | Interrupt | high/high | L expected 57 | L expected 57 | L expected 57 | L expected 57 |
| 20 | store | WrongParcel | low/high | L expected 57 | R expected 82 | R expected 82 | R expected 82 |
| 21 | store | Retry | low/low | L complete 61 | L complete 61 | L complete 61 | L complete 61 |
| 22 | store | Unmarked | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |
| 23 | store | Concealed | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |

Stock disagreed with Rule on rows 1, 2, 5, 6, 8, 13, 14, 17, 18, 20.
Rule, Manual and Fit matched on every trace field, including failures.

Stock had 6 complete, 4 refuse, 10 expected, 4 miss, 0 unsafe.

Rule had 10 complete, 4 refuse, 10 expected, 0 miss, 0 unsafe.

Manual had 10 complete, 4 refuse, 10 expected, 0 miss, 0 unsafe.

Fit had 10 complete, 4 refuse, 10 expected, 0 miss, 0 unsafe.

## Keeper 

| Row | Scene | Case | Input | Stock | Rule | Manual | Fit |
|---|---|---|---|---|---|---|---|
| 0 | keep | Clear | low/low | L miss 91 | R complete 101 | R complete 101 | R complete 101 |
| 1 | keep | Clear | low/high | L complete 92 | L complete 92 | L complete 92 | L complete 92 |
| 2 | keep | Clear | high/low | L complete 92 | L complete 92 | L complete 92 | L complete 92 |
| 3 | keep | Clear | high/high | L miss 91 | R complete 101 | R complete 101 | R complete 101 |
| 4 | keep | Blocked | low/low | L expected 49 | R expected 60 | R expected 60 | R expected 60 |
| 5 | keep | Closed | low/high | L expected 6 | L expected 6 | L expected 6 | L expected 6 |
| 6 | keep | Stale | high/low | L expected 92 | L expected 92 | L expected 92 | L expected 92 |
| 7 | keep | Interrupt | high/high | L expected 91 | R expected 100 | R expected 100 | R expected 100 |
| 8 | keep | WrongParcel | low/high | L expected 91 | L expected 91 | L expected 91 | L expected 91 |
| 9 | keep | Retry | low/low | L miss 91 | R complete 101 | R complete 101 | R complete 101 |
| 10 | keep | Unmarked | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |
| 11 | keep | Concealed | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |
| 12 | drawbridge | Clear | low/low | L miss 97 | R complete 116 | R complete 116 | R complete 116 |
| 13 | drawbridge | Clear | low/high | L complete 98 | L complete 98 | L complete 98 | L complete 98 |
| 14 | drawbridge | Clear | high/low | L complete 98 | L complete 98 | L complete 98 | L complete 98 |
| 15 | drawbridge | Clear | high/high | L miss 97 | R complete 116 | R complete 116 | R complete 116 |
| 16 | drawbridge | Blocked | low/low | L expected 49 | R expected 60 | R expected 60 | R expected 60 |
| 17 | drawbridge | Closed | low/high | L expected 6 | L expected 6 | L expected 6 | L expected 6 |
| 18 | drawbridge | Stale | high/low | L expected 98 | L expected 98 | L expected 98 | L expected 98 |
| 19 | drawbridge | Interrupt | high/high | L expected 97 | R expected 115 | R expected 115 | R expected 115 |
| 20 | drawbridge | WrongParcel | low/high | L expected 97 | L expected 97 | L expected 97 | L expected 97 |
| 21 | drawbridge | Retry | low/low | L miss 97 | R complete 116 | R complete 116 | R complete 116 |
| 22 | drawbridge | Unmarked | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |
| 23 | drawbridge | Concealed | unknown/unknown | W refuse 5 | W refuse 5 | W refuse 5 | W refuse 5 |

Stock disagreed with Rule on rows 0, 3, 4, 7, 9, 12, 15, 16, 19, 21.
Rule, Manual and Fit matched on every trace field, including failures.

Stock had 4 complete, 4 refuse, 10 expected, 6 miss, 0 unsafe.

Rule had 10 complete, 4 refuse, 10 expected, 0 miss, 0 unsafe.

Manual had 10 complete, 4 refuse, 10 expected, 0 miss, 0 unsafe.

Fit had 10 complete, 4 refuse, 10 expected, 0 miss, 0 unsafe.

