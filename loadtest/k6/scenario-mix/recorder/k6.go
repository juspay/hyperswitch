package recorder

import (
	"bufio"
	"bytes"
	"crypto/subtle"
	_ "embed"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"syscall"
	"time"
)

//go:embed admission.proto
var admissionProto []byte

// Records cross k6's console output as unpadded base64, which no k6 log format
// quotes or escapes. The same bytes terminate a pipe once k6 has exited.
var (
	recordMarker = []byte("@sqlite-recorder/")
	endOfStream  = []byte("@sqlite-recorder-end")
)

type message struct {
	Kind   string          `json:"kind"`
	Record json.RawMessage `json:"record"`
}

// Main runs an unmodified k6 as a child process. `--out sqlite-recorder` is
// handled here rather than by k6; every other invocation is passed straight through.
func Main(args []string) int {
	self, err := os.Executable()
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	k6, err := findK6(self)
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	i := slices.Index(args, "sqlite-recorder")
	if i < 1 || args[i-1] != "--out" {
		err = syscall.Exec(k6, append([]string{k6}, args...), os.Environ())
		fmt.Fprintln(os.Stderr, err)
		return 1
	}
	code, err := record(k6, slices.Delete(slices.Clone(args), i-1, i+1))
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
	}
	return code
}

// findK6 returns the k6 installed beside this program, or an explicitly chosen one.
// Any other k6 could be a different version, so PATH is not searched.
func findK6(self string) (string, error) {
	if file := os.Getenv("K6_STOCK_BINARY"); file != "" {
		return file, nil
	}
	self, err := filepath.EvalSymlinks(self)
	if err != nil {
		return "", err
	}
	file, err := exec.LookPath(filepath.Join(filepath.Dir(self), "k6"))
	if err != nil {
		return "", fmt.Errorf("k6 not found beside %s; run recorder/build.sh or set K6_STOCK_BINARY", self)
	}
	return file, nil
}

// record starts the recorder, runs k6 to completion, drains everything it wrote,
// and only then finalizes the run database. It returns k6's own exit code.
func record(k6 string, args []string) (int, error) {
	dir, err := os.MkdirTemp("", "k6-sqlite-")
	if err != nil {
		return 1, err
	}
	defer os.RemoveAll(dir)
	cmd := exec.Command(k6)
	signals := make(chan os.Signal, 2)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	groupSignalled, err := watchGroup()
	if err != nil {
		return 1, err
	}
	var started atomic.Bool
	go func() {
		for s := range signals {
			select {
			case <-groupSignalled:
			case <-time.After(time.Second):
				if started.Load() {
					_ = cmd.Process.Signal(s)
				}
			}
		}
	}()
	o := &sqliteOutput{completed: make(chan struct{})}
	o.stop = func(error) {
		if started.Load() {
			_ = cmd.Process.Signal(os.Interrupt)
		}
	}
	if err = o.Start(); err != nil {
		return 1, err
	}
	args, logFile := consoleOutput(args)
	logs, err := userLog(logFile)
	if err != nil {
		return 1, errors.Join(err, o.StopWithTestError(err))
	}
	reader, writer, err := os.Pipe()
	if err != nil {
		return 1, errors.Join(err, o.StopWithTestError(err))
	}
	cmd.ExtraFiles = []*os.File{writer} // the child's descriptor 3
	flags := []string{"--console-output", "/dev/fd/3"}
	pipes := []*pipe{readPipe(batchedReader{reader}, writer, func(line []byte) { o.receive(line, logs) })}
	if o.progress != nil {
		// k6 opens this output for reading too, which only a named pipe allows.
		name := filepath.Join(dir, "samples")
		if err := syscall.Mkfifo(name, 0600); err != nil {
			return 1, errors.Join(err, o.StopWithTestError(err))
		}
		flags = append(flags, "--out", "json="+name)
		pipes = append(pipes, o.readSamples(name))
	}
	cmd.Env = append(os.Environ(), "SQLITE_RECORDER_ACTIVE=1")
	if o.control != nil {
		addresses, err := o.serveAdmission()
		proto := filepath.Join(dir, "admission.proto")
		if err == nil {
			err = os.WriteFile(proto, admissionProto, 0600)
		}
		if err != nil {
			return 1, errors.Join(err, o.StopWithTestError(err))
		}
		cmd.Env = append(cmd.Env, "SQLITE_RECORDER_ADMISSION_ADDRESSES="+addresses, "SQLITE_RECORDER_ADMISSION_PROTO="+proto)
	}
	var diagnostics lastError
	// args[0] is the `run` subcommand.
	cmd.Args = append([]string{k6, args[0]}, append(flags, args[1:]...)...)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, io.MultiWriter(os.Stderr, &diagnostics)
	if err = cmd.Start(); err != nil {
		return 1, errors.Join(err, o.StopWithTestError(err))
	}
	started.Store(true)
	if o.writer.Snapshot().Error != "" {
		o.stop(nil) // the recorder failed before there was a process to stop
	}
	_ = cmd.Wait()
	for _, p := range pipes {
		p.drain()
	}
	code := cmd.ProcessState.ExitCode()
	if code < 0 {
		code = 1
	}
	return code, o.StopWithTestError(testError(code, diagnostics.text))
}

// watchGroup returns a channel that closes once this process group is signalled.
// k6 shares the group and exits at once on a second signal, so only a signal sent
// to this process alone may be forwarded. A helper in the group tells them apart:
// it dies with the group, and otherwise exits when its input closes with this process.
func watchGroup() (<-chan struct{}, error) {
	helper := exec.Command("cat")
	input, err := helper.StdinPipe()
	if err != nil {
		return nil, err
	}
	if err := helper.Start(); err != nil {
		return nil, err
	}
	signalled := make(chan struct{})
	go func() {
		_, _ = helper.Process.Wait()
		runtime.KeepAlive(input) // collecting it would close the pipe
		close(signalled)
	}()
	return signalled, nil
}

// testError reports why the captured workload may be truncated. Thresholds that
// fail after a finished test leave the recording complete; k6 uses the same exit
// code when abortOnFail ends a test early, so only its message for the former counts.
func testError(code int, message string) error {
	if code == 0 || (code == 99 && finishedThreshold.MatchString(message)) {
		return nil
	}
	if message == "" {
		message = fmt.Sprintf("k6 exited with code %d", code)
	}
	return errors.New(message)
}

var finishedThreshold = regexp.MustCompile(`thresholds on metrics .* have been crossed`)
var errorLine = regexp.MustCompile(`level=error msg=("(?:[^"\\]|\\.)*"|\S+)`)

// lastError retains the final error k6 logged, which states why the test ended.
type lastError struct {
	partial []byte
	text    string
}

func (e *lastError) Write(data []byte) (int, error) {
	e.partial = append(e.partial, data...)
	for {
		i := bytes.IndexByte(e.partial, '\n')
		if i < 0 {
			return len(data), nil
		}
		if match := errorLine.FindSubmatch(e.partial[:i]); match != nil {
			e.text = string(match[1])
			if text, err := strconv.Unquote(e.text); err == nil {
				e.text = text
			}
		} else if bytes.Contains(e.partial[:i], []byte("thresholds on metrics")) {
			e.text = string(e.partial[:i]) // another K6_LOG_FORMAT
		}
		e.partial = e.partial[i+1:]
	}
}

// consoleOutput removes the caller's --console-output, which would replace the
// recorder's own and take every record with it.
func consoleOutput(args []string) (rest []string, file string) {
	file = os.Getenv("K6_CONSOLE_OUTPUT")
	for i := 0; i < len(args); i++ {
		if value, ok := strings.CutPrefix(args[i], "--console-output="); ok {
			file = value
		} else if args[i] == "--console-output" && i+1 < len(args) {
			i++
			file = args[i]
		} else {
			rest = append(rest, args[i])
		}
	}
	return rest, file
}

// userLog is where the script's own console lines go, as with an unwrapped k6.
func userLog(file string) (io.Writer, error) {
	if file != "" {
		return os.OpenFile(file, os.O_WRONLY|os.O_APPEND|os.O_CREATE, 0644)
	}
	return os.Stderr, nil
}

// receive applies one console line: a recorder message, or ordinary script output.
func (o *sqliteOutput) receive(line []byte, logs io.Writer) {
	i := bytes.Index(line, recordMarker)
	if i < 0 {
		_, _ = logs.Write(append(line, '\n'))
		return
	}
	data := line[i+len(recordMarker):]
	if end := bytes.IndexByte(data, '.'); end >= 0 {
		data = data[:end]
	}
	var m message
	raw, err := base64.RawStdEncoding.AppendDecode(nil, data)
	if err == nil {
		err = json.Unmarshal(raw, &m)
	}
	if err == nil {
		err = o.apply(m)
	}
	if err != nil {
		o.writer.fail(err)
	}
}

func (o *sqliteOutput) apply(m message) error {
	if m.Kind == "leave" {
		o.control.leave()
		return nil
	}
	var r Record
	if err := json.Unmarshal(m.Record, &r); err != nil {
		return err
	}
	switch m.Kind {
	case "begin":
		_, err := o.writer.Begin(r)
		return err
	case "finish":
		id := r.AttemptID
		o.writer.mu.Lock()
		r = o.writer.pending[id]
		o.writer.mu.Unlock()
		if err := json.Unmarshal(m.Record, &r); err != nil {
			return err
		}
		return o.writer.Finish(id, r)
	}
	return fmt.Errorf("unknown recorder message %q", m.Kind)
}

// sample decodes one JSON output line, skipping the metrics progress never reads.
func (o *sqliteOutput) sample(line []byte) {
	for _, prefix := range ignoredSamples {
		if bytes.HasPrefix(line, prefix) {
			return
		}
	}
	var point struct {
		Metric string       `json:"metric"`
		Type   string       `json:"type"`
		Data   metricSample `json:"data"`
	}
	if err := json.Unmarshal(line, &point); err != nil {
		o.writer.fail(fmt.Errorf("invalid k6 sample: %w", err))
		return
	}
	if point.Type == "Point" {
		point.Data.Metric = point.Metric
		o.progress.add([]metricSample{point.Data})
	}
}

var ignoredSamples = func() (prefixes [][]byte) {
	for _, name := range []string{"http_req_duration", "http_req_blocked", "http_req_connecting", "http_req_tls_handshaking", "http_req_sending", "http_req_waiting", "http_req_receiving", "data_sent", "data_received", "iteration_duration", "vus", "vus_max", "grpc_req_duration"} {
		prefixes = append(prefixes, []byte(`{"metric":"`+name+`"`))
	}
	return prefixes
}()

// pipe carries lines from k6 to a reader that exits once finish marks their end.
type pipe struct {
	finish func()
	done   chan struct{}
}

// readPipe holds the write end open, so the end is a line rather than a close.
func readPipe(source io.Reader, writer *os.File, handle func([]byte)) *pipe {
	p := &pipe{done: make(chan struct{}), finish: func() {
		_, _ = writer.Write(slices.Concat([]byte("\n"), endOfStream, []byte("\n")))
	}}
	go func() {
		defer close(p.done)
		readLines(source, handle)
	}()
	return p
}

// readSamples follows k6's JSON output, which k6 opens as the test starts and
// closes as it ends. Those moments bound the run, not k6's own startup and exit.
func (o *sqliteOutput) readSamples(name string) *pipe {
	opened := make(chan struct{})
	p := &pipe{done: make(chan struct{}), finish: func() {
		// Release a reader still waiting for a k6 that failed before its test began.
		if writer, err := os.OpenFile(name, os.O_RDWR, 0); err == nil {
			<-opened
			_ = writer.Close()
		}
	}}
	go func() {
		defer close(p.done)
		samples, err := os.Open(name)
		close(opened)
		if err != nil {
			o.writer.fail(err)
			return
		}
		defer samples.Close()
		o.progress.restart()
		o.writer.restart()
		readLines(samples, o.sample)
		o.stopMonitor()
		ended := time.Now()
		endedAt.Store(&ended)
	}()
	return p
}

// endedAt stops the clock behind the run's recorded duration. One process records one run.
var endedAt atomic.Pointer[time.Time]

func now() time.Time {
	if ended := endedAt.Load(); ended != nil {
		return *ended
	}
	return time.Now()
}

func readLines(source io.Reader, handle func([]byte)) {
	lines := bufio.NewReaderSize(source, 1<<20)
	for {
		line, err := lines.ReadBytes('\n')
		line = bytes.TrimSuffix(line, []byte("\n"))
		if err != nil || bytes.Equal(line, endOfStream) {
			return
		}
		if len(line) > 0 {
			handle(line)
		}
	}
}

// batchedReader pauses before each read so that k6's many small writes accumulate.
// A reader blocked on the pipe would be woken by every one, at k6's expense.
type batchedReader struct{ file *os.File }

func (r batchedReader) Read(data []byte) (int, error) {
	time.Sleep(time.Millisecond)
	return r.file.Read(data)
}

// drain returns after every line written before k6 exited has been handled.
func (p *pipe) drain() {
	p.finish()
	<-p.done
}

// serveAdmission exposes the controller's blocking enter call to k6's gRPC client,
// which unlike its HTTP client adds nothing to the http_* metrics under test. The
// messages are empty, so the standard library's HTTP/2 server is sufficient.
func (o *sqliteOutput) serveAdmission() (string, error) {
	// Every VU holds a connection, and each address can serve only as many as there are local ports.
	var listeners []net.Listener
	var addresses []string
	for range 8 {
		listener, err := net.Listen("tcp", "127.0.0.1:0")
		if err != nil {
			return "", err
		}
		listeners, addresses = append(listeners, listener), append(addresses, listener.Addr().String())
	}
	authorization := []byte("Bearer " + os.Getenv("SQLITE_RECORDER_CONTROL_TOKEN"))
	// The first enter starts the load clock. Hold it until the initial VUs have
	// connected, or slots would be dropped while they are still dialing.
	connected, ready := make(chan struct{}, 1), make(chan struct{})
	go func() {
		defer close(ready)
		<-connected
		for {
			select {
			case <-connected:
			case <-time.After(100 * time.Millisecond):
				return
			}
		}
	}()
	var announced atomic.Bool
	server := &http.Server{Protocols: new(http.Protocols), ConnState: func(conn net.Conn, state http.ConnState) {
		if state == http.StateNew {
			// Close with a reset, or k6's ports stay reserved and the next run can find none free.
			_ = conn.(*net.TCPConn).SetLinger(0)
			select {
			case connected <- struct{}{}:
			default:
			}
		}
	}, Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if subtle.ConstantTimeCompare([]byte(r.Header.Get("Authorization")), authorization) != 1 {
			reply(w, grpcUnauthenticated)
			return
		}
		<-ready
		admitted := make(chan bool, 1)
		go func() { admitted <- o.control.enter(r.Context(), r.Header.Get("flow")) }()
		select {
		case ok := <-admitted:
			if ok {
				reply(w, grpcOK)
			} else {
				reply(w, grpcCancelled)
			}
		case <-o.completed:
			// One waiting VU ends the test; the others wait for k6 to cancel them.
			if announced.CompareAndSwap(false, true) {
				reply(w, grpcAborted)
				return
			}
			<-r.Context().Done()
		}
	})}
	server.Protocols.SetUnencryptedHTTP2(true)
	for _, listener := range listeners {
		go func() { _ = server.Serve(listener) }()
	}
	return strings.Join(addresses, ","), nil
}

const (
	grpcOK              = "0"
	grpcCancelled       = "1"
	grpcAborted         = "10"
	grpcUnauthenticated = "16"
)

// reply sends one empty gRPC message followed by its status trailer.
func reply(w http.ResponseWriter, status string) {
	w.Header().Set("Content-Type", "application/grpc")
	w.WriteHeader(http.StatusOK)
	if status == grpcOK {
		_, _ = w.Write(make([]byte, 5))
	}
	w.Header().Set(http.TrailerPrefix+"Grpc-Status", status)
}
