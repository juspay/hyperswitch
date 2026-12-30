package recorder

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"sync"
	"time"
)

type sqliteOutput struct {
	writer       *Writer
	stop         func(error)
	stopMonitor  func()
	progressFile string
	progress     *progressCollector
	control      *loadControl
	completed    chan struct{}
}

// Start opens the run database and optionally starts authenticated load control
// and periodic progress reporting. Required paths and run metadata come from the
// environment; setup errors fail startup.
func (o *sqliteOutput) Start() error {
	file := os.Getenv("SQLITE_RECORDER_DB")
	runID := os.Getenv("SQLITE_RECORDER_RUN_ID")
	if file == "" || runID == "" {
		return errors.New("SQLITE_RECORDER_DB and SQLITE_RECORDER_RUN_ID are required")
	}
	metadata := map[string]interface{}{}
	if raw := os.Getenv("SQLITE_RECORDER_METADATA"); raw != "" {
		if err := json.Unmarshal([]byte(raw), &metadata); err != nil {
			return err
		}
	}
	w, err := NewWriter(file, runID, DefaultSettings(), metadata)
	if err != nil {
		return err
	}
	w.SetStop(o.stop)
	o.writer = w
	o.progressFile = os.Getenv("SQLITE_RECORDER_PROGRESS_FILE")
	if o.progressFile != "" {
		o.progress = newProgressCollector(metadata)
	}
	if file := os.Getenv("SQLITE_RECORDER_CONTROL_FILE"); file != "" {
		c, err := newLoadControl(metadata, file, os.Getenv("SQLITE_RECORDER_CONTROL_TOKEN"), func() { close(o.completed) })
		if err != nil {
			_ = w.Close(err)
			return err
		}
		o.control = c
	}
	monitorStop, monitorDone := make(chan struct{}), make(chan struct{})
	o.stopMonitor = sync.OnceFunc(func() { close(monitorStop); <-monitorDone })
	go func() {
		defer close(monitorDone)
		interval := 10 * time.Second
		if o.progressFile != "" {
			interval = time.Second
		}
		ticker := time.NewTicker(interval)
		defer ticker.Stop()
		for {
			select {
			case <-monitorStop:
				return
			case <-ticker.C:
				if o.progressFile != "" {
					o.writeProgress()
					continue
				}
				raw, _ := json.Marshal(w.Snapshot())
				fmt.Fprintf(os.Stderr, "SQLite recorder progress: %s\n", raw)
			}
		}
	}()
	return nil
}

// StopWithTestError stops progress polling, drains and closes the writer, then
// publishes final telemetry and releases load control. A controller-completed run
// with no in-flight work clears the stop error before completeness is evaluated.
func (o *sqliteOutput) StopWithTestError(err error) error {
	if o.writer == nil {
		return nil
	}
	o.stopMonitor()
	if o.control != nil && o.control.snapshot().State == "completed" && o.control.snapshot().InFlight == 0 {
		err = nil
	}
	result := o.writer.Close(err)
	o.writeProgress()
	if o.control != nil {
		o.control.close()
	}
	stats := o.writer.Snapshot()
	raw, _ := json.Marshal(stats)
	fmt.Fprintf(os.Stderr, "SQLite recorder: %s\n", raw)
	if os.Getenv("SQLITE_RECORDER_REQUIRED") != "" {
		fmt.Printf("recorder: %s\n", raw)
	}
	return result
}
