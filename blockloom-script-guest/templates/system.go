// The SYSTEM_NAME system, in Go (TinyGo). It runs once per fixed tick with no
// actor of its own, after every actor's scripts, in its place in the Systems
// list. It has no "myself": broadcast, set variables or name the actor it
// acts on. Play builds it through go/build.sh.
package main

import (
	"example.com/guest/internal/blockloom/script/acts"
	"example.com/guest/internal/blockloom/script/entry"
	"go.bytecodealliance.org/cm"
)

// abi.rs verb numbers (blockloom-core/src/script/abi.rs).
const (
	actBroadcast = 13
	actLog       = 19
)

const beatSeconds = 10.0

var clock float32

func act(what uint32, text string) {
	acts.Act(what, text, "", "", cm.ToList([]float64{}))
}

func init() {
	entry.Exports.Start = func() { act(actLog, "SYSTEM_NAME started") }
	entry.Exports.Tick = func(dt float32) {
		clock += dt
		if clock >= beatSeconds {
			clock -= beatSeconds
			act(actBroadcast, "beat")
		}
	}
	entry.Exports.Frame = func(dt float32) {}
	entry.Exports.UI = func(dt float32) {}
	entry.Exports.Stop = func() {}
	entry.Exports.Destroy = func() {}
	// Broadcasts and input from the tick before, once each, in the order they
	// fired. kind is an abi.rs EVENT_* number.
	entry.Exports.OnEvent = func(kind uint32, n0, n1, n2, n3 float64) {}
}

func main() {}
