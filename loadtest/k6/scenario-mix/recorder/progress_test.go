package recorder

import (
	"encoding/json"
	"testing"
)

func TestProgressHTTPDisplayCountsPaymentConfirmOnly(t *testing.T) {
	p := newProgressCollector(map[string]interface{}{})
	for _, operation := range []string{"pm_session_confirm", "payment_create", "payment_confirm"} {
		tags := metricTags{"operation": operation}
		p.add([]metricSample{
			{Metric: "http_reqs", Tags: tags, Value: 10},
			{Metric: "http_req_failed", Tags: tags, Value: 1},
		})
	}
	if p.state.HTTPAttempts != 30 || p.state.HTTPErrors != 3 || p.state.ConfirmHTTPAttempts != 10 || p.state.ConfirmHTTPErrors != 1 {
		t.Fatalf("wrong HTTP counters: %+v", p.state)
	}
}

func TestProgressCountsSuccessesWithoutDoubleCountingPhases(t *testing.T) {
	p := newProgressCollector(map[string]interface{}{"scenarios": []interface{}{map[string]interface{}{"name": "guest"}}})
	samples := []metricSample{}
	for name, value := range map[string]float64{"scenario_success_guest": 10, "scenario_success_guest_p1": 10, "scenario_failure_guest": 2, "iterations": 12, "http_reqs": 40, "http_req_failed": 1, "payment_confirm_ms_guest": 123} {
		samples = append(samples, metricSample{Metric: name, Value: value})
	}
	p.add(samples)
	var result liveProgress
	if err := json.Unmarshal(p.bytes(Stats{Enqueued: 40, Persisted: 39}), &result); err != nil {
		t.Fatal(err)
	}
	if result.Flows["guest"].Successes != 10 || result.Flows["guest"].Failures != 2 || result.Iterations != 12 {
		t.Fatalf("wrong counters: %+v", result)
	}
	if result.Flows["guest"].P90 == nil || *result.Flows["guest"].P90 != 123 {
		t.Fatal("latency missing")
	}
	if result.Recorder.Persisted != 39 {
		t.Fatal("recorder snapshot missing")
	}
}

func TestProgressLatencyWindowIsBoundedAndResets(t *testing.T) {
	p := newProgressCollector(map[string]interface{}{"scenarios": []interface{}{map[string]interface{}{"name": "guest"}}})
	samples := make([]metricSample, 20000)
	for i := range samples {
		samples[i] = metricSample{Metric: "payment_confirm_ms_guest", Value: float64(i)}
	}
	p.add(samples)
	if len(p.state.Flows["guest"].latencies) != 8192 {
		t.Fatal("unbounded latency window")
	}
	p.bytes(Stats{})
	if len(p.state.Flows["guest"].latencies) != 0 {
		t.Fatal("window did not reset")
	}
}

func TestServerLatencyWindowPreservesZeroAndResets(t *testing.T) {
	p := newProgressCollector(map[string]interface{}{"scenarios": []interface{}{map[string]interface{}{"name": "guest"}}})
	for _, name := range []string{"payment_confirm_server_latency_ms", "payment_confirm_server_ms_guest"} {
		for _, value := range []float64{0, 10, 30} {
			p.add([]metricSample{{Metric: name, Value: value}})
		}
	}
	var result liveProgress
	if err := json.Unmarshal(p.bytes(Stats{}), &result); err != nil {
		t.Fatal(err)
	}
	if result.ServerP99 == nil || *result.ServerP99 != 10 || result.Flows["guest"].ServerP99 == nil || *result.Flows["guest"].ServerP99 != 10 || len(result.ServerSamples) != 3 || result.ServerSamples[0] != 0 {
		t.Fatalf("wrong server latency: %+v", result)
	}
	if err := json.Unmarshal(p.bytes(Stats{}), &result); err != nil {
		t.Fatal(err)
	}
	if result.ServerP99 != nil || result.Flows["guest"].ServerP99 != nil {
		t.Fatal("missing samples reported as latency")
	}
}
