//! Playmode witnesses use the same input messages as the visible controls.
use super::*;

fn until(condition: V) -> K {
    K::WaitUntil { condition }
}
fn test(a: &mut Actor, name: &str, steps: Vec<K>) {
    on(a, K::WhenTestRuns { name: name.into() }, steps)
}

impl Plan<'_> {
    fn begin(&self, exercise: i32) -> Vec<K> {
        vec![
            set("Exercise", n(exercise)),
            wait(0.2),
            expect(self.one(), "Expected one individual and one seed"),
            expect(self.grounded(), "No support contact"),
            expect(owns(""), "Already held"),
            expect(var("Eye in range"), "Eye does not sense target"),
        ]
    }
    fn call(&self) -> K {
        if self.call == Call::Hold {
            set("Test key", n(1))
        } else {
            post("Tap call")
        }
    }
    fn finish(&self) -> Vec<K> {
        vec![
            set("Test move", n(self.direction())),
            until(is("Phase", 6)),
            wait(0.06),
            expect(self.confirmed(), "Actual receiver never took the item"),
            expect(is("Deliveries", 1), "Wrong delivery count"),
            expect(
                eq(var("Last holder"), V::text(self.dock)),
                "Saved the wrong receiver",
            ),
            expect(is("Transfer count", 1), "Duplicate delivery"),
        ]
    }
    pub(in super::super) fn tests(&self, a: &mut Actor) {
        let mut live = self.begin(1);
        live.extend([
            if self.call == Call::Hold {
                post("Tap call")
            } else {
                set("Test key", n(1))
            },
            wait(0.2),
            expect(all([owns(""), is("Extension", 0)]), "Wrong call worked"),
            self.call(),
            wait(0.05),
            post("Move seed"),
            until(is("Phase", 3)),
            wait(0.04),
            expect(self.held(), "Lost grip contact"),
            expect(
                near(var("Grasp height"), n(self.target + 6.)),
                "Missed the moved seed",
            ),
            expect(is("Checkpoint", 1), "No held checkpoint"),
            expect(
                eq(var("Last holder"), V::text(self.arm)),
                "Saved the wrong holder",
            ),
            set("Test move", n(-self.direction())),
            wait(0.12),
            expect(is("Phase", 3), "Wrong delivery direction worked"),
            set("Test move", n(0)),
            post(if self.end == 0. {
                "Move nest"
            } else {
                "Toggle shutter"
            }),
            wait(0.1),
            expect(not(self.clear()), "Route did not close"),
            set("Test move", n(self.direction())),
            wait(0.24),
            expect(
                all([self.held(), is("Phase", 3), near(var("Extension"), n(HOLD))]),
                "Moved on a closed route",
            ),
            set("Test move", n(0)),
            post(if self.end == 0. {
                "Move nest"
            } else {
                "Toggle shutter"
            }),
            post("Move support"),
            wait(0.15),
            expect(
                all([self.clear(), not(var("Firm ground"))]),
                "Support contact survived departure",
            ),
            set("Test move", n(self.direction())),
            wait(0.25),
            expect(
                all([self.held(), is("Phase", 3), near(var("Extension"), n(HOLD))]),
                "Moved without support",
            ),
            post("Move support"),
        ]);
        live.extend(self.finish());
        live.push(pass());
        test(a, "Live response", live);

        let mut lifecycle = self.begin(2);
        lifecycle.extend([
            self.call(),
            until(is("Phase", 3)),
            expect(self.held(), "Missing initial hold"),
            switch(OUTSIDE),
        ]);
        test(a, "Unload and return", lifecycle);
        let mut first = vec![
            until(is("Phase", 3)),
            expect(self.held(), "Wrong owner after returning"),
            expect(self.one(), "Duplicated seed or creature"),
        ];
        first.extend(self.finish());
        first.push(switch(OUTSIDE));
        let second = vec![
            until(is("Phase", 6)),
            set("Test move", n(self.direction())),
            post("Tap call"),
            wait(0.2),
            expect(self.confirmed(), "Missing delivered seed"),
            expect(is("Transfer count", 1), "Repeated transfer"),
            expect(is("Deliveries", 1), "Lost delivery"),
            pass(),
        ];
        on(
            a,
            K::WhenSceneStarts,
            vec![when(
                is("Exercise", 2),
                vec![
                    when(is("Returns", 1), first),
                    when(is("Returns", 2), second),
                ],
            )],
        );
    }
}
