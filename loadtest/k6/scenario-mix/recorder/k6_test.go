package recorder

import (
	"bytes"
	"database/sql"
	"encoding/base64"
	"os"
	"path/filepath"
	"slices"
	"testing"
)

func encoded(text string) string {
	return "@sqlite-recorder/" + base64.RawStdEncoding.EncodeToString([]byte(text)) + "."
}

func TestConsoleLinesAreRecordedOrForwarded(t *testing.T) {
	file := filepath.Join(t.TempDir(), "run.sqlite")
	w, err := NewWriter(file, "run", DefaultSettings(), nil)
	if err != nil {
		t.Fatal(err)
	}
	o, logs := &sqliteOutput{writer: w}, &bytes.Buffer{}
	reader, writer, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	p := readPipe(batchedReader{reader}, writer, func(line []byte) { o.receive(line, logs) })
	begin := encoded(`{"kind":"begin","record":{"attempt_id":4294967297,"flow_id":"f","operation":"payment_create","payment_id":"kept","entity_type":"payment"}}`)
	finish := encoded(`{"kind":"finish","record":{"attempt_id":4294967297,"api_status_code":200,"status":"succeeded"}}`)
	// k6's logfmt and terminal formats, around ordinary output and a line cut short by a kill.
	_, _ = writer.WriteString("time=\"t\" level=info msg=" + begin + "\nscript output\nINFO[0001] " + finish + "    \npartial")
	p.drain()
	var id int64
	var status, payment string
	if err := w.Close(nil); err != nil {
		t.Fatal(err)
	}
	db, err := sql.Open("sqlite3", file)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if err := db.QueryRow("SELECT attempt_id,status,payment_id FROM request_events").Scan(&id, &status, &payment); err != nil {
		t.Fatal(err)
	}
	if id != 4294967297 || status != "succeeded" || payment != "kept" {
		t.Fatalf("wrong record: %d %s %s", id, status, payment)
	}
	if logs.String() != "script output\npartial\n" {
		t.Fatalf("wrong forwarded output: %q", logs)
	}
}

func TestLastErrorAcrossWrites(t *testing.T) {
	var e lastError
	for _, chunk := range []string{"level=error msg=first\nlevel=err", "or msg=\"k6 said \\\"stop\\\"\" hint=x\nlevel=info msg=done\n"} {
		_, _ = e.Write([]byte(chunk))
	}
	if e.text != `k6 said "stop"` {
		t.Fatalf("got %q", e.text)
	}
}

func TestThresholdErrorsInOtherLogFormats(t *testing.T) {
	for _, line := range []string{
		`{"level":"error","msg":"thresholds on metrics 'bad' were crossed; at least one has abortOnFail enabled, stopping test prematurely"}`,
		"thresholds on metrics 'bad' were crossed; at least one has abortOnFail enabled, stopping test prematurely",
	} {
		var e lastError
		_, _ = e.Write([]byte(line + "\n"))
		if e.text != line || testError(99, e.text) == nil {
			t.Fatalf("early abort not recognised: %q", e.text)
		}
	}
}

func TestConsoleOutputFlagIsTaken(t *testing.T) {
	for _, flag := range [][]string{{"--console-output", "x"}, {"--console-output=x"}} {
		rest, file := consoleOutput(slices.Concat([]string{"run"}, flag, []string{"script.js"}))
		if file != "x" || !slices.Equal(rest, []string{"run", "script.js"}) {
			t.Fatalf("got %v %q", rest, file)
		}
	}
}

func TestFindK6BesideTheRealExecutable(t *testing.T) {
	installed, linked, other := t.TempDir(), t.TempDir(), t.TempDir()
	for _, file := range []string{filepath.Join(installed, "k6-sqlite"), filepath.Join(installed, "k6"), filepath.Join(other, "k6")} {
		if err := os.WriteFile(file, []byte("#!/bin/sh\n"), 0700); err != nil {
			t.Fatal(err)
		}
	}
	link := filepath.Join(linked, "k6-sqlite")
	if err := os.Symlink(filepath.Join(installed, "k6-sqlite"), link); err != nil {
		t.Fatal(err)
	}
	t.Setenv("K6_STOCK_BINARY", "")
	t.Setenv("PATH", other)
	want, err := filepath.EvalSymlinks(filepath.Join(installed, "k6"))
	if err != nil {
		t.Fatal(err)
	}
	if got, err := findK6(link); err != nil || got != want {
		t.Fatalf("got %q, %v; want %q", got, err, want)
	}
	if err := os.Remove(want); err != nil {
		t.Fatal(err)
	}
	if got, err := findK6(link); err == nil {
		t.Fatalf("used an unrelated k6: %q", got)
	}
}
