package main

import (
	"os"

	recorder "hyperswitch.local/loadtest-recorder"
)

// main runs an unmodified k6, recording its traffic when asked to.
func main() { os.Exit(recorder.Main(os.Args[1:])) }
